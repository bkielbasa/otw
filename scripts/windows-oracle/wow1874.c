/* KERNEL32's GetSystemWow64DirectoryA and W, which Inno Setup 5 looks up
 * to tell 64-bit Windows (#1874), whether ADVAPI32 has RegDeleteKeyExA
 * and W, and SHLWAPI's StrToIntExW and A and StrToInt64ExW and A, which
 * the Python installer's bootstrapper imports (#1876), beside StrToIntW
 * and A.
 *
 * Built: cl /nologo /W3 wow1874.c shlwapi.lib
 * Prints lines of
 *   dir A|W size=N buf=0|1 -> ret=R err=E text="..." next=XX
 *   proc DLL!NAME present|missing
 *   int FN flags=F in="TEXT" -> ret=R value=V err=E
 * TEXT as \uXXXX for anything outside printable ASCII; V the value
 * written (55555555 or 5555555555555555 left alone), in hex.
 */
#include <windows.h>
#include <shlwapi.h>
#include <stdio.h>

static const WCHAR *texts[] = {
    L"123", L"-123", L"+123", L" 123", L"\t123", L"\n123", L"\r123", L"\v123", L"\f123",
    L"  -12", L"- 12", L"+-1", L"--1", L"0123", L"12abc", L"1 2", L"", L" ", L"abc", L"-",
    L"0x1A", L"0X1a", L"-0x1A", L"+0x1A", L" 0x10", L"0x", L"0xG", L"x1A", L"0x 1", L"00x1",
    L"1A", L"0x-1",
    L"2147483647", L"2147483648", L"4294967295", L"4294967296", L"-2147483648", L"-2147483649",
    L"0x7FFFFFFF", L"0x80000000", L"0xFFFFFFFF", L"0x100000000", L"-0xFFFFFFFF",
    L"9223372036854775807", L"9223372036854775808", L"-9223372036854775808",
    L"18446744073709551615", L"18446744073709551616", L"99999999999999999999",
    L"0x7FFFFFFFFFFFFFFF", L"0xFFFFFFFFFFFFFFFF", L"0x1FFFFFFFFFFFFFFFF",
    L"\x0663\x0664", L"\xFF11\xFF12", L"\x00A0" L"5", L"\x3000" L"5",
};

static const DWORD flags[] = { 0, 1, 2, 3, 4, 0x80000000 };

static void show(const WCHAR *text)
{
    for (; *text; text++) {
        if (*text >= 0x20 && *text < 0x7F && *text != '"' && *text != '\\') putchar((char)*text);
        else printf("\\u%04X", *text);
    }
}

static void dirs(void)
{
    static const UINT sizes[] = { 0, 1, 18, 19, 20, 64 };
    int wide, i, b;
    for (wide = 0; wide < 2; wide++)
        for (b = 0; b < 2; b++)
            for (i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
                char a[80];
                WCHAR w[80];
                UINT ret, k;
                memset(a, 0x41, sizeof a);
                for (k = 0; k < 80; k++) w[k] = 0x41;
                SetLastError(0xdead);
                __try {
                    if (wide) ret = GetSystemWow64DirectoryW(b ? w : NULL, sizes[i]);
                    else ret = GetSystemWow64DirectoryA(b ? a : NULL, sizes[i]);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    printf("dir %c size=%u buf=%d -> fault\n", wide ? 'W' : 'A', sizes[i], b);
                    continue;
                }
                printf("dir %c size=%u buf=%d -> ret=%u err=%lu text=\"", wide ? 'W' : 'A', sizes[i], b, ret,
                       GetLastError());
                if (b) {
                    for (k = 0; k < sizes[i] && k < 79; k++) {
                        unsigned c = wide ? w[k] : (unsigned char)a[k];
                        if (!c) break;
                        if (c == 0x41) { printf("<A>"); continue; }
                        putchar((char)c);
                    }
                    printf("\" next=%02X\n", wide ? w[k] : (unsigned char)a[k]);
                } else {
                    printf("\" next=--\n");
                }
            }
}

static void proc(const char *dll, const char *name)
{
    HMODULE m = LoadLibraryA(dll);
    printf("proc %s!%s %s\n", dll, name, m && GetProcAddress(m, name) ? "present" : "missing");
}

static void ints(void)
{
    int t, f;
    for (t = 0; t < (int)(sizeof texts / sizeof texts[0]); t++) {
        const WCHAR *w = texts[t];
        char a[80];
        int k, ansi = 1;
        for (k = 0; w[k]; k++) {
            if (w[k] > 0x7F) ansi = 0;
            a[k] = (char)w[k];
        }
        a[k] = 0;
        for (f = 0; f < (int)(sizeof flags / sizeof flags[0]); f++) {
            int v;
            LONGLONG v64;
            BOOL ret;
            DWORD err;
#define ONE(FN, ARG, VAR, FMT)                                                    \
    VAR = (sizeof VAR == 4) ? 0x55555555 : (LONGLONG)0x5555555555555555;           \
    SetLastError(0xdead);                                                          \
    ret = FN(ARG, flags[f], &VAR);                                                 \
    err = GetLastError();                                                          \
    printf("int " #FN " flags=%lX in=\"", flags[f]);                               \
    show(w);                                                                       \
    printf("\" -> ret=%d value=" FMT " err=%lu\n", ret, VAR, err);
            ONE(StrToIntExW, w, v, "%08X")
            ONE(StrToInt64ExW, w, v64, "%016llX")
            if (ansi) {
                ONE(StrToIntExA, a, v, "%08X")
                ONE(StrToInt64ExA, a, v64, "%016llX")
            }
        }
        printf("int StrToIntW in=\"");
        show(w);
        printf("\" -> %08X\n", StrToIntW(w));
        if (ansi) {
            printf("int StrToIntA in=\"");
            show(w);
            printf("\" -> %08X\n", StrToIntA(a));
        }
    }
    /* A NULL text. */
    {
        int v = 0x55555555;
        BOOL ret;
        SetLastError(0xdead);
        __try {
            ret = StrToIntExW(NULL, 0, &v);
            printf("int StrToIntExW NULL -> ret=%d value=%08X err=%lu\n", ret, v, GetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("int StrToIntExW NULL -> fault\n");
        }
        v = 0x55555555;
        SetLastError(0xdead);
        __try {
            ret = StrToIntExA(NULL, 0, &v);
            printf("int StrToIntExA NULL -> ret=%d value=%08X err=%lu\n", ret, v, GetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("int StrToIntExA NULL -> fault\n");
        }
    }
}

int main(void)
{
    BOOL wow = FALSE;
    setvbuf(stdout, NULL, _IONBF, 0);
    IsWow64Process(GetCurrentProcess(), &wow);
    printf("pointer=%d wow64=%d\n", (int)sizeof(void *) * 8, wow);
    dirs();
    proc("kernel32.dll", "GetSystemWow64DirectoryA");
    proc("kernel32.dll", "GetSystemWow64DirectoryW");
    proc("advapi32.dll", "RegDeleteKeyExA");
    proc("advapi32.dll", "RegDeleteKeyExW");
    proc("shlwapi.dll", "StrToIntExA");
    proc("shlwapi.dll", "StrToIntExW");
    proc("shlwapi.dll", "StrToInt64ExA");
    proc("shlwapi.dll", "StrToInt64ExW");
    ints();
    return 0;
}
