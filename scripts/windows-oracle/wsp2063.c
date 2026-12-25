/* wsprintfA and wvsprintfA with a 64-bit program's arguments (#2063): how
 * many bytes of the argument list each conversion takes (a 64-bit
 * program's every argument is an 8-byte slot), which size prefixes USER32
 * knows (I, I32, I64, ll, l, h), how wide %p is, and the result's length.
 *
 * Built: cl /nologo /W3 wsp2063.c user32.lib (x86 and x64)
 * Prints one line per call: `FN FORMAT -> ret=R out="TEXT"`. Each format
 * ends in `|%d` with 777 after its own argument: the 777 shows where the
 * next argument was read from.
 */
#include <windows.h>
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

static int v(char *out, const char *format, ...)
{
    va_list list;
    int ret;
    va_start(list, format);
    ret = wvsprintfA(out, format, list);
    va_end(list);
    return ret;
}

#define BOTH(fmt, ...)                                    \
    do {                                                  \
        char out[1100];                                   \
        int ret;                                          \
        memset(out, 0, sizeof out);                       \
        ret = wsprintfA(out, fmt, __VA_ARGS__);           \
        show("wsprintfA", fmt, ret, out);                 \
        memset(out, 0, sizeof out);                       \
        ret = v(out, fmt, __VA_ARGS__);                   \
        show("wvsprintfA", fmt, ret, out);                \
    } while (0)

int main(void)
{
    static char text[] = "abc";
    static WCHAR wtext[] = L"wide";
    void *ptr = (void *)(INT_PTR)0x12345678;
    LONGLONG big = 0x123456789ALL;
    INT_PTR neg = -2;

    printf("sizeof(void*)=%d\n", (int)sizeof(void *));
    BOTH("%d|%d", 42, 777);
    BOTH("%d|%d", big, 777);
    BOTH("%u|%d", -1, 777);
    BOTH("%x|%d", 0xBEEF, 777);
    BOTH("%ld|%d", 42L, 777);
    BOTH("%lx|%d", 0xBEEFL, 777);
    BOTH("%hd|%d", 0x12345, 777);
    BOTH("%hu|%d", 0x12345, 777);
    BOTH("%p|%d", ptr, 777);
    BOTH("%p|%d", (void *)(INT_PTR)0x1234, 777);
    BOTH("%p|%d", (void *)neg, 777);
    BOTH("%Id|%d", neg, 777);
    BOTH("%Iu|%d", neg, 777);
    BOTH("%Ix|%d", neg, 777);
    BOTH("%I32d|%d", 42, 777);
    BOTH("%I32x|%d", 0xBEEF, 777);
    BOTH("%I64d|%d", big, 777);
    BOTH("%I64u|%d", big, 777);
    BOTH("%I64x|%d", big, 777);
    BOTH("%I64X|%d", big, 777);
    BOTH("%lld|%d", big, 777);
    BOTH("%llx|%d", big, 777);
    BOTH("%s|%d", text, 777);
    BOTH("%hs|%d", text, 777);
    BOTH("%ls|%d", wtext, 777);
    BOTH("%S|%d", wtext, 777);
    BOTH("%c|%d", 'q', 777);
    BOTH("%lc|%d", L'w', 777);
    BOTH("%5.2s|%d", text, 777);
    BOTH("%-6d|%d", 5, 777);
    BOTH("%#x|%d", 255, 777);
    BOTH("%08lX|%d", 0xABCDL, 777);
    BOTH("%s %s|%d", text, text, 777);
    return 0;
}
