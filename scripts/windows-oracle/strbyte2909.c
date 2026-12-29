/*
 * What SHLWAPI's StrFormatByteSizeA, StrFormatByteSizeW and
 * StrFormatByteSize64A write and return (#2909).
 *
 *   cl /nologo /W3 strbyte2909.c shlwapi.lib user32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <shlwapi.h>
#include <stdio.h>

static void text(const char *label, const WCHAR *s)
{
    printf(" %s \"", label);
    for (; *s; s++) {
        if (*s >= 32 && *s < 127)
            putchar((int)*s);
        else
            printf("\\u%04x", (unsigned)*s);
    }
    printf("\"");
}

static void atext(const char *label, const char *s)
{
    printf(" %s \"", label);
    for (; *s; s++) {
        if ((unsigned char)*s >= 32 && (unsigned char)*s < 127)
            putchar(*s);
        else
            printf("\\x%02x", (unsigned char)*s);
    }
    printf("\"");
}

static void one(LONGLONG n)
{
    WCHAR w[64];
    char a[64], d[64];
    PWSTR rw;
    PSTR ra;

    lstrcpyW(w, L"~");
    lstrcpyA(a, "~");
    lstrcpyA(d, "~");
    rw = StrFormatByteSizeW(n, w, 64);
    ra = StrFormatByteSize64A(n, a, 64);
    printf("n %lld", n);
    text("W", w);
    atext("A64", a);
    printf(" ret %d %d", rw == w, ra == a);
    if (n >= 0 && n <= 0xFFFFFFFFLL) {
        ra = StrFormatByteSizeA((DWORD)n, d, 64);
        atext("A", d);
        printf(" %d", ra == d);
    }
    printf("\n");
}

static void sized(LONGLONG n, int size)
{
    WCHAR w[64];
    char a[64];
    PWSTR rw;
    PSTR ra;
    DWORD ew, ea;
    int i;

    for (i = 0; i < 63; i++) {
        w[i] = L'~';
        a[i] = '~';
    }
    w[63] = 0;
    a[63] = 0;
    SetLastError(1234);
    rw = StrFormatByteSizeW(n, w, (UINT)size);
    ew = GetLastError();
    SetLastError(1234);
    ra = StrFormatByteSize64A(n, a, (UINT)size);
    ea = GetLastError();
    w[20] = 0;
    a[20] = 0;
    printf("size %lld %d", n, size);
    text("W", w);
    atext("A64", a);
    printf(" ret %d %d error %lu %lu\n", rw == w ? 1 : rw ? 2 : 0, ra == a ? 1 : ra ? 2 : 0, ew, ea);
}

static void locale_part(const char *name, const WCHAR *decimal, const WCHAR *thousand, const WCHAR *grouping, const WCHAR *digits)
{
    static const LONGLONG values[] = { 0, 1000, 1023, 1024, 1536, 23506, 1048575, 1040187392, 1125899906842624LL * 1500 };
    int i;

    SetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SDECIMAL, decimal);
    SetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_STHOUSAND, thousand);
    SetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SGROUPING, grouping);
    SetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_IDIGITS, digits);
    printf("locale %s\n", name);
    for (i = 0; i < (int)(sizeof values / sizeof values[0]); i++)
        one(values[i]);
}

int main(void)
{
    static const LONGLONG fixed[] = {
        0, 1, 2, 10, 99, 100, 532, 999, 1000, 1001, 1022, 1023, 1024, 1025,
        1034, 1035, 1340, 2047, 2048, 10239, 10240, 10342, 23506, 102399, 102400,
        1022975, 1023999, 1024000, 1047552, 1048575, 1048576, 2400016,
        1048576000, 1073741823, 1073741824, 2400000000LL, 4294967295LL, 4294967296LL,
        1099511627775LL, 1099511627776LL, 1125899906842623LL, 1125899906842624LL,
        1152921504606846975LL, 1152921504606846976LL, 0x7FFFFFFFFFFFFFFFLL,
        -1, -532, -1023, -1024, -1536, -1048576, (-0x7FFFFFFFFFFFFFFFLL - 1)
    };
    LONGLONG unit;
    int i, j;

    setvbuf(stdout, NULL, _IONBF, 0);
    for (i = 0; i < (int)(sizeof fixed / sizeof fixed[0]); i++)
        one(fixed[i]);
    /* Around the places where a digit count or a unit changes, in each unit. */
    for (i = 1, unit = 1024; i <= 6; i++, unit *= 1024) {
        static const int whole[] = { 1, 9, 10, 99, 100, 999, 1000, 1023 };
        for (j = 0; j < 8; j++) {
            if (i == 6 && whole[j] > 7)
                continue;
            one(unit * whole[j] - 1);
            one(unit * whole[j]);
            one(unit * whole[j] + unit / 2);
            one(unit * whole[j] + unit - 1);
        }
    }
    for (i = 0; i <= 12; i++) {
        sized(1340, i);
        sized(532, i);
    }
    sized(1340, 64);
    locale_part("comma-dot", L",", L".", L"3;0", L"2");
    locale_part("long-separators", L"<>", L"##", L"2;0", L"0");
    locale_part("back", L".", L",", L"3;0", L"2");
    return 0;
}
