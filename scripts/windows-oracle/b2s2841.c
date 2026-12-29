/* CryptBinaryToStringA/W's text for every format (0 to 0x14) and line end
 * flag over 0 to 65 bytes, and what it answers for a buffer too small, no
 * length, no bytes, unknown formats and flags (#2841).
 *
 * The bytes are 0x15 * i + 0x07 for i = 0, 1, ... The text is printed
 * escaped (\r, \n, \t, \\); long ones as their length and FNV-1a hash too.
 *
 * cl /nologo /W3 /MT b2s2841.c crypt32.lib
 */
#include <windows.h>
#include <wincrypt.h>
#include <stdio.h>
#include <string.h>

static BYTE data[4096];

static void escaped(const char *s, DWORD n)
{
    DWORD i;
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == '\r') printf("\\r");
        else if (c == '\n') printf("\\n");
        else if (c == '\t') printf("\\t");
        else if (c == '\\') printf("\\\\");
        else if (c < 32 || c > 126) printf("\\x%02x", c);
        else putchar(c);
    }
}

static unsigned fnv(const char *s, DWORD n)
{
    unsigned h = 2166136261u;
    DWORD i;
    for (i = 0; i < n; i++) h = (h ^ (unsigned char)s[i]) * 16777619u;
    return h;
}

static void text(DWORD bytes, DWORD flags)
{
    static char out[65536];
    static WCHAR wide[65536];
    DWORD need = 0, size, wsize, i, e;
    BOOL ok, wok, same = 1;
    SetLastError(12345);
    ok = CryptBinaryToStringA(data, bytes, flags, NULL, &need);
    e = GetLastError();
    printf("text bytes=%lu flags=%08lx ask=%d", bytes, flags, ok);
    if (!ok) {
        printf(" error=%lu need=%lu\n", e, need);
        return;
    }
    memset(out, 'Z', sizeof out);
    size = sizeof out;
    ok = CryptBinaryToStringA(data, bytes, flags, out, &size);
    wsize = 65536;
    wok = CryptBinaryToStringW(data, bytes, flags, wide, &wsize);
    for (i = 0; i <= size && i < 65536; i++)
        if (wide[i] != (WCHAR)(unsigned char)out[i]) same = 0;
    printf(" need=%lu ok=%d size=%lu end=%d wide=%d hash=%08x ", need, ok, size, out[size], wok && wsize == size && same, fnv(out, size));
    if (size < 400) escaped(out, size);
    else printf("...");
    printf("\n");
}

static void edge(const char *name, const BYTE *in, DWORD bytes, DWORD flags, BOOL buffer, DWORD size, BOOL length)
{
    char out[256];
    DWORD n = size, e, i, touched = 0;
    BOOL ok = 0, fault = 0;
    memset(out, 'Z', sizeof out);
    SetLastError(12345);
    __try {
        ok = CryptBinaryToStringA(in, bytes, flags, buffer ? out : NULL, length ? &n : NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = 1;
    }
    e = GetLastError();
    for (i = 0; i < sizeof out; i++)
        if (out[i] != 'Z') touched = i + 1;
    printf("edge %s size=%lu ok=%d error=%lu n=%lu touched=%lu fault=%d\n", name, size, ok, e, n, touched, fault);
}

int main(void)
{
    static const DWORD lengths[] = {0, 1, 3, 8, 9, 15, 16, 17, 32, 47, 48, 49, 65};
    static const DWORD ends[] = {0, 0x40000000, 0x80000000, 0xC0000000};
    DWORD f, i, k;
    for (i = 0; i < sizeof data; i++) data[i] = (BYTE)(0x15 * i + 0x07);
    for (f = 0; f <= 0x14; f++)
        for (i = 0; i < sizeof lengths / sizeof *lengths; i++) text(lengths[i], f);
    for (k = 1; k < 4; k++)
        for (f = 0; f <= 0x0D; f++) {
            text(3, f | ends[k]);
            text(17, f | ends[k]);
            text(49, f | ends[k]);
        }
    /* The address' width past 64 KiB, and the other flags. */
    for (f = 1; f <= 0x0C; f++) text(4096, f);
    for (k = 4; k < 30; k++) text(17, 1u | (1u << (k + 1)));
    for (k = 8; k < 30; k++) text(17, 4u | (1u << k));

    edge("fits", data, 3, 1, 1, 7, 1);
    edge("one short", data, 3, 1, 1, 6, 1);
    edge("no room", data, 3, 1, 1, 0, 1);
    edge("header short", data, 3, 0, 1, 10, 1);
    edge("binary fits", data, 3, 2, 1, 3, 1);
    edge("binary short", data, 3, 2, 1, 2, 1);
    edge("no length", data, 3, 1, 1, 7, 0);
    edge("no bytes", NULL, 3, 1, 1, 7, 1);
    edge("no bytes none", NULL, 0, 1, 1, 7, 1);
    edge("none", data, 0, 1, 1, 7, 1);
    edge("bad format", data, 3, 0x20, 1, 7, 1);
    edge("bad format ask", data, 3, 0x20, 0, 7, 1);
    edge("any", data, 3, 7, 1, 100, 1);
    return 0;
}
