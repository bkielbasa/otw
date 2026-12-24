/* CRYPT32's CryptStringToBinaryW and A, as Inno Setup 6's setup looks
 * them up at start (#1850): each format (CRYPT_STRING_BASE64HEADER to
 * CRYPT_STRING_HEXRAW, the _ANY ones, STRICT) of a set of texts, the size
 * asked without a buffer, the bytes with a buffer of that size and the
 * answer with one byte less; what pdwSkip and pdwFlags get; a length and
 * no length (a terminated text); NULL size and NULL text.
 *
 * Built: cl /nologo /W3 str1850.c crypt32.lib
 * Prints lines of
 *   W|A flags=F len=L in="TEXT" buf=NULL|N -> ret=R err=E size=S skip=K fmt=G bytes=HEX
 * TEXT with \\ \r \n \t escaped.
 */
#include <windows.h>
#include <wincrypt.h>
#include <stdio.h>
#include <string.h>

static const char *texts[] = {
    "SGVsbG8=",
    "SGVsbG8",
    "SGVs bG8=",
    "SGVsbG8=\r\n",
    "SGVs\r\nbG8=\r\n",
    "SGVsbG8=xyz",
    "SGVsbG8=SGk=",
    "S=GVsbG8",
    "-----BEGIN CERTIFICATE-----\r\nSGVsbG8=\r\n-----END CERTIFICATE-----\r\n",
    "-----BEGIN NEW CERTIFICATE REQUEST-----\nSGVsbG8=\n-----END NEW CERTIFICATE REQUEST-----\n",
    "-----BEGIN X509 CRL-----\r\nSGVsbG8=\r\n-----END X509 CRL-----\r\n",
    "-----BEGIN FOO-----\r\nSGVsbG8=\r\n-----END FOO-----\r\n",
    "48656c6c6f",
    "48656C6C6F",
    "48 65 6c 6c 6f",
    "48 65\r\n6c 6c 6f\r\n",
    "486",
    "4865zz",
    "0000  48 65 6c 6c 6f                                    Hello\r\n",
    "48 65 6c 6c 6f                                    Hello\r\n",
    "Hello",
    "",
    "  ",
    "\r\n",
    "AA==",
    "AAA=",
    "AAAA",
    "A",
    "AB",
    "ABC",
};

static const DWORD formats[] = {
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13,
    0x20000001, 0x2000000c, 0x20000004, 0x20000006,
};

static void escaped(const char *text, DWORD len)
{
    DWORD i;
    for (i = 0; i < len; i++) {
        char c = text[i];
        if (c == '\\') printf("\\\\");
        else if (c == '\r') printf("\\r");
        else if (c == '\n') printf("\\n");
        else if (c == '\t') printf("\\t");
        else putchar(c);
    }
}

/* One call: `buf` 0 for none, else its size; `len` 0 for a terminated text. */
static DWORD one(int wide, DWORD flags, const char *text, DWORD len, int buf, DWORD bufsize)
{
    BYTE out[512];
    WCHAR wtext[512];
    DWORD size = buf ? bufsize : 0x5555, skip = 0x7777, fmt = 0x7777, i, n = (DWORD)strlen(text);
    BOOL ret;
    memset(out, 0xCC, sizeof out);
    for (i = 0; i <= n; i++)
        wtext[i] = (WCHAR)(unsigned char)text[i];
    SetLastError(0);
    if (wide)
        ret = CryptStringToBinaryW(wtext, len, flags, buf ? out : NULL, &size, &skip, &fmt);
    else
        ret = CryptStringToBinaryA(text, len, flags, buf ? out : NULL, &size, &skip, &fmt);
    printf("%c flags=%x len=%u in=\"", wide ? 'W' : 'A', flags, len);
    escaped(text, len ? len : n);
    if (buf)
        printf("\" buf=%u", bufsize);
    else
        printf("\" buf=NULL");
    printf(" -> ret=%d err=%u size=%u skip=%u fmt=%u bytes=", ret, GetLastError(), size, skip, fmt);
    if (buf) {
        for (i = 0; i < bufsize + 1 && i < sizeof out; i++)
            printf("%02x", out[i]);
    }
    printf("\n");
    return ret ? size : 0xFFFFFFFF;
}

static void round_of(int wide, DWORD flags, const char *text, DWORD len)
{
    DWORD size = one(wide, flags, text, len, 0, 0);
    if (size == 0xFFFFFFFF || size > 400)
        return;
    one(wide, flags, text, len, 1, size);
    if (size > 0)
        one(wide, flags, text, len, 1, size - 1);
}

int main(void)
{
    size_t t, f;
    DWORD size, skip, fmt;
    BYTE out[16];
    BOOL ret;
    for (f = 0; f < sizeof formats / sizeof formats[0]; f++)
        for (t = 0; t < sizeof texts / sizeof texts[0]; t++)
            round_of(1, formats[f], texts[t], 0);
    /* A, for the formats Inno and others ask. */
    for (t = 0; t < sizeof texts / sizeof texts[0]; t++) {
        round_of(0, 1, texts[t], 0);
        round_of(0, 4, texts[t], 0);
        round_of(0, 0xc, texts[t], 0);
        round_of(0, 7, texts[t], 0);
    }
    /* A length shorter than the text. */
    round_of(1, 1, "SGVsbG8=xyz", 8);
    round_of(1, 1, "SGVsbG8=xyz", 4);
    round_of(1, 0xc, "48656c6c6f", 4);
    round_of(1, 0xc, "48656c6c6f", 3);
    round_of(1, 2, "Hello", 3);
    /* NULL size, NULL text, no skip and flags. */
    SetLastError(0);
    ret = CryptStringToBinaryW(L"SGVsbG8=", 0, 1, out, NULL, NULL, NULL);
    printf("null size -> ret=%d err=%u\n", ret, GetLastError());
    size = 16;
    SetLastError(0);
    ret = CryptStringToBinaryW(NULL, 0, 1, out, &size, NULL, NULL);
    printf("null text -> ret=%d err=%u size=%u\n", ret, GetLastError(), size);
    size = 16;
    SetLastError(0);
    ret = CryptStringToBinaryW(L"SGVsbG8=", 0, 1, out, &size, NULL, NULL);
    printf("no skip and flags -> ret=%d err=%u size=%u\n", ret, GetLastError(), size);
    size = 16;
    skip = fmt = 0x7777;
    SetLastError(0);
    ret = CryptStringToBinaryW(L"SGVsbG8=", 0, 0x40000001, out, &size, &skip, &fmt);
    printf("flags 40000001 -> ret=%d err=%u size=%u skip=%u fmt=%u\n", ret, GetLastError(), size, skip, fmt);
    return 0;
}
