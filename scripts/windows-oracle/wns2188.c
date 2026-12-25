/* SHLWAPI's wnsprintfA/W and wvnsprintfA/W with a program's arguments
 * (#2188): which size prefixes they know (I, I32, I64, ll, l, h), how wide
 * %p is, whether they format floating point, how many bytes of the
 * argument list each conversion takes, and the result's length.
 *
 * Built: cl /nologo /W3 wns2188.c shlwapi.lib (x86 and x64)
 * Prints one line per call: `FN FORMAT -> ret=R out="TEXT"`. Each format
 * ends in `|%d` with 777 after its own argument: the 777 shows where the
 * next argument was read from. The W functions' text is printed as
 * escaped ASCII (\uXXXX above 0x7E).
 */
#include <windows.h>
#include <shlwapi.h>
#include <stdio.h>
#include <stdarg.h>

static void show(const char *fn, const char *format, int ret, const char *out)
{
    const char *p;
    printf("%s ", fn);
    for (p = format; *p; p++) putchar(*p);
    printf(" -> ret=%d out=\"", ret);
    for (p = out; *p; p++) {
        unsigned char c = (unsigned char)*p;
        if (c >= 0x20 && c < 0x7F && c != '"' && c != '\\') putchar((char)c);
        else printf("\\x%02X", c);
    }
    printf("\"\n");
}

static void show_w(const char *fn, const char *format, int ret, const WCHAR *out)
{
    const char *p;
    const WCHAR *q;
    printf("%s ", fn);
    for (p = format; *p; p++) putchar(*p);
    printf(" -> ret=%d out=\"", ret);
    for (q = out; *q; q++) {
        WCHAR c = *q;
        if (c >= 0x20 && c < 0x7F && c != '"' && c != '\\') putchar((char)c);
        else printf("\\u%04X", (unsigned)c);
    }
    printf("\"\n");
}

static int va(char *out, int size, const char *format, ...)
{
    va_list list;
    int ret;
    va_start(list, format);
    ret = wvnsprintfA(out, size, format, list);
    va_end(list);
    return ret;
}

static int vw(WCHAR *out, int size, const WCHAR *format, ...)
{
    va_list list;
    int ret;
    va_start(list, format);
    ret = wvnsprintfW(out, size, format, list);
    va_end(list);
    return ret;
}

/* The A functions with `fmt` and argument `a1`, the W ones with L"" fmt
 * and `w1` (a string conversion's argument differs), each then 777. */
#define ALL(fmt, a1, w1)                                       \
    do {                                                       \
        char out[1100];                                        \
        WCHAR wout[1100];                                      \
        int ret;                                               \
        memset(out, 0, sizeof out);                            \
        ret = wnsprintfA(out, 1100, fmt, a1, 777);             \
        show("wnsprintfA", fmt, ret, out);                     \
        memset(out, 0, sizeof out);                            \
        ret = va(out, 1100, fmt, a1, 777);                     \
        show("wvnsprintfA", fmt, ret, out);                    \
        memset(wout, 0, sizeof wout);                          \
        ret = wnsprintfW(wout, 1100, L"" fmt, w1, 777);        \
        show_w("wnsprintfW", fmt, ret, wout);                  \
        memset(wout, 0, sizeof wout);                          \
        ret = vw(wout, 1100, L"" fmt, w1, 777);                \
        show_w("wvnsprintfW", fmt, ret, wout);                 \
    } while (0)

#define SAME(fmt, a1) ALL(fmt, a1, a1)

int main(void)
{
    static char text[] = "abc";
    static WCHAR wtext[] = L"wide";
    void *ptr = (void *)(INT_PTR)0x12345678;
    LONGLONG big = 0x123456789ALL;
    INT_PTR neg = -2;

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("sizeof(void*)=%d\n", (int)sizeof(void *));
    SAME("%d|%d", 42);
    SAME("%d|%d", big);
    SAME("%u|%d", -1);
    SAME("%x|%d", 0xBEEF);
    SAME("%ld|%d", 42L);
    SAME("%lx|%d", 0xBEEFL);
    SAME("%hd|%d", 0x12345);
    SAME("%hu|%d", 0x12345);
    SAME("%p|%d", ptr);
    SAME("%p|%d", (void *)(INT_PTR)0x1234);
    SAME("%p|%d", (void *)neg);
    SAME("%Id|%d", neg);
    SAME("%Iu|%d", neg);
    SAME("%Ix|%d", neg);
    SAME("%I32d|%d", 42);
    SAME("%I32x|%d", 0xBEEF);
    SAME("%I64d|%d", big);
    SAME("%I64u|%d", big);
    SAME("%I64x|%d", big);
    SAME("%I64X|%d", big);
    SAME("%lld|%d", big);
    SAME("%llx|%d", big);
    ALL("%s|%d", text, wtext);
    SAME("%hs|%d", text);
    SAME("%ls|%d", wtext);
    ALL("%S|%d", wtext, text);
    SAME("%c|%d", 'q');
    SAME("%lc|%d", L'w');
    ALL("%5.2s|%d", text, wtext);
    SAME("%-6d|%d", 5);
    SAME("%#x|%d", 255);
    SAME("%08lX|%d", 0xABCDL);
    SAME("%f|%d", 1.5);
    SAME("%e|%d", 1.5);
    SAME("%g|%d", 1.5);
    SAME("%Lf|%d", 1.5);
    SAME("%o|%d", 8);
    SAME("%i|%d", 7);
    SAME("%X|%d", 0xBEEF);
    /* Round 2: flags, precisions and conversions the first left out. */
    SAME("%.3d|%d", 7);
    SAME("%.0d|%d", 0);
    SAME("%+d|%d", 7);
    SAME("% d|%d", 7);
    SAME("%05d|%d", -7);
    SAME("%-05d|%d", 7);
    SAME("%#o|%d", 8);
    SAME("%#X|%d", 255);
    SAME("%#x|%d", 0);
    SAME("%.3x|%d", 0xA);
    SAME("%5c|%d", 'q');
    SAME("%-3c|%d", 'q');
    SAME("%05s|%d", text);
    SAME("%hc|%d", 'q');
    SAME("%wc|%d", L'w');
    SAME("%ws|%d", wtext);
    ALL("%C|%d", L'W', 'n');
    SAME("%E|%d", 1.5);
    SAME("%G|%d", 1.5);
    SAME("%b|%d", 5);
    SAME("%Ld|%d", 5);
    SAME("%qd|%d", big);
    SAME("%hhd|%d", 0x1234);
    SAME("%I|%d", 5);
    SAME("%Ip|%d", ptr);
    SAME("%lp|%d", ptr);
    SAME("%10p|%d", ptr);
    SAME("%-20p|%d", ptr);
    SAME("%#p|%d", ptr);
    SAME("%*d|%d", 5);
    SAME("%.*d|%d", 5);
    SAME("%%|%d", 5);
    SAME("%I64|%d", 5);
    SAME("%-+5d|%d", 7);
    SAME("%u|%d", -7);
    {
        int n = -1;
        char out[100];
        WCHAR wout[100];
        int ret = wnsprintfA(out, 100, "ab%ncd|%d", &n, 777);
        show("wnsprintfA", "ab%ncd|%d", ret, out);
        printf("  n=%d\n", n);
        n = -1;
        ret = wnsprintfW(wout, 100, L"ab%ncd|%d", &n, 777);
        show_w("wnsprintfW", "ab%ncd|%d", ret, wout);
        printf("  n=%d\n", n);
        ret = wnsprintfA(out, 100, "%*d|%d", 5, 42, 777);
        show("wnsprintfA", "%*d(5, 42)|%d", ret, out);
        ret = wnsprintfA(out, 100, "%.*d|%d", 4, 42, 777);
        show("wnsprintfA", "%.*d(4, 42)|%d", ret, out);
    }
    /* Last, in case a NULL string faults. */
    SAME("%.2s|%d", (char *)NULL);
    SAME("%s|%d", (char *)NULL);
    SAME("%ls|%d", (WCHAR *)NULL);
    printf("done\n");
    return 0;
}
