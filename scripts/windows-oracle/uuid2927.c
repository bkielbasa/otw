// What RPCRT4's small UUID functions answer (#2927): UuidIsNil, UuidEqual,
// UuidCompare, UuidCreateNil and UuidFromString.
//
//   cl /MT uuid2927.c rpcrt4.lib
#include <windows.h>
#include <rpc.h>
#include <stdio.h>
#include <string.h>

static void hex(const void *p)
{
    int i;
    for (i = 0; i < 16; i++) printf("%02x", ((const BYTE *)p)[i]);
}
static void from(const char *text)
{
    wchar_t wide[200];
    UUID u;
    RPC_STATUS s;
    int i;
    for (i = 0; text[i]; i++) wide[i] = (BYTE)text[i];
    wide[i] = 0;
    memset(&u, 0xcc, sizeof u);
    s = UuidFromStringA((RPC_CSTR)text, &u);
    printf("from A [%s]: %ld ", text, s); hex(&u); printf("\n");
    memset(&u, 0xcc, sizeof u);
    s = UuidFromStringW((RPC_WSTR)wide, &u);
    printf("from W [%s]: %ld ", text, s); hex(&u); printf("\n");
}

int main(void)
{
    UUID a, b, nil;
    RPC_STATUS s;
    int r, i, sign;
    setvbuf(stdout, NULL, _IONBF, 0);
    memset(&nil, 0xcc, sizeof nil);
    s = UuidCreateNil(&nil);
    printf("create nil: %ld ", s); hex(&nil); printf("\n");
    memset(&a, 0, sizeof a);
    a.Data4[7] = 1;
    s = 0x7777; r = UuidIsNil(&nil, &s); printf("is nil, nil: %d status %ld\n", r, s);
    s = 0x7777; r = UuidIsNil(&a, &s); printf("is nil, last byte 1: %d status %ld\n", r, s);
    s = 0x7777; r = UuidIsNil(NULL, &s); printf("is nil, NULL: %d status %ld\n", r, s);

    b = a;
    s = 0x7777; r = UuidEqual(&a, &b, &s); printf("equal, same: %d status %ld\n", r, s);
    s = 0x7777; r = UuidEqual(&a, &nil, &s); printf("equal, other: %d status %ld\n", r, s);
    s = 0x7777; r = UuidEqual(NULL, &nil, &s); printf("equal, NULL and nil: %d status %ld\n", r, s);
    s = 0x7777; r = UuidEqual(&a, NULL, &s); printf("equal, other and NULL: %d status %ld\n", r, s);
    s = 0x7777; r = UuidEqual(NULL, NULL, &s); printf("equal, NULL and NULL: %d status %ld\n", r, s);

    s = 0x7777; r = UuidCompare(&a, &b, &s); printf("compare, same: %d status %ld\n", r, s);
    s = 0x7777; r = UuidCompare(NULL, &nil, &s); printf("compare, NULL and nil: %d status %ld\n", r, s);
    s = 0x7777; r = UuidCompare(NULL, &a, &s); printf("compare, NULL and other: %d status %ld\n", r, s);
    s = 0x7777; r = UuidCompare(&a, NULL, &s); printf("compare, other and NULL: %d status %ld\n", r, s);
    s = 0x7777; r = UuidCompare(NULL, NULL, &s); printf("compare, NULL and NULL: %d status %ld\n", r, s);
    // Each byte in memory: 1 against 0, and 0x80 against 0x7f.
    for (i = 0; i < 16; i++) {
        memset(&a, 0, sizeof a); memset(&b, 0, sizeof b);
        ((BYTE *)&a)[i] = 1;
        r = UuidCompare(&a, &b, &s);
        sign = UuidCompare(&b, &a, &s);
        ((BYTE *)&a)[i] = 0x80; ((BYTE *)&b)[i] = 0x7f;
        printf("compare byte %d: 1 to 0 %d, 0 to 1 %d, 80 to 7f %d\n", i, r, sign, UuidCompare(&a, &b, &s));
    }
    // Two bytes that disagree: which of a field's counts more.
    for (i = 0; i < 15; i++) {
        memset(&a, 0, sizeof a); memset(&b, 0, sizeof b);
        ((BYTE *)&a)[i] = 1; ((BYTE *)&b)[i + 1] = 1;
        printf("compare byte %d to %d: %d\n", i, i + 1, UuidCompare(&a, &b, &s));
    }

    from("12345678-9abc-def0-1234-56789abcdef0");
    from("12345678-9ABC-DEF0-1234-56789ABCDEF0");
    from("{12345678-9abc-def0-1234-56789abcdef0}");
    from("12345678-9abc-def0-1234-56789abcdef");
    from("12345678-9abc-def0-1234-56789abcdef0a");
    from("12345678-9abc-def0-1234-56789abcdef0 ");
    from(" 12345678-9abc-def0-1234-56789abcdef0");
    from("12345678-9abc-def0-1234-56789abcdeg0");
    from("g2345678-9abc-def0-1234-56789abcdef0");
    from("123456789abc-def0-1234-56789abcdef0a");
    from("12345678-9abc-def0-123456789abcdef0a");
    from("");
    memset(&a, 0xcc, sizeof a);
    s = UuidFromStringA(NULL, &a); printf("from A NULL: %ld ", s); hex(&a); printf("\n");
    memset(&a, 0xcc, sizeof a);
    s = UuidFromStringW(NULL, &a); printf("from W NULL: %ld ", s); hex(&a); printf("\n");
    printf("done\n");
    return 0;
}
