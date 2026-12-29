/* rgv2742.c: what RegGetValueA and RegGetValueW answer for flags ea2694.c
 * did not try (#2742): each unknown bit, the two RRF_SUBKEY_WOW64 flags
 * with no subkey, an empty one, one that is there and one that is not,
 * both flags at once, REG_BINARY values of 0 to 16 bytes asked for as
 * RRF_RT_DWORD and RRF_RT_QWORD, and size-only calls of a type the flags
 * do not take.
 *
 * Values are made under HKEY_CURRENT_USER\Software\otw2742rgv, and (for the
 * views) in both views of HKEY_LOCAL_MACHINE\Software\otw2742rgv; both are
 * deleted at the end. Each line: case, result, type (0xaa: not written),
 * size (not written: the room given), the first 20 bytes of the buffer
 * (cc: not written).
 *
 * cl /nologo /W3 /MT rgv2742.c advapi32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")

#ifndef RRF_SUBKEY_WOW6464KEY
#define RRF_SUBKEY_WOW6464KEY 0x00010000
#endif
#ifndef RRF_SUBKEY_WOW6432KEY
#define RRF_SUBKEY_WOW6432KEY 0x00020000
#endif
#define W64 RRF_SUBKEY_WOW6464KEY
#define W32 RRF_SUBKEY_WOW6432KEY

/* data: 1 a buffer, 0 none (a size-only call). */
static void rgv(const char *name, HKEY key, const char *sub, const char *value, DWORD flags, DWORD room, int with_data)
{
    int wide, i;
    for (wide = 0; wide < 2; wide++) {
        BYTE data[64];
        DWORD type = 0xAA, size = room;
        LONG ret;
        memset(data, 0xCC, sizeof data);
        if (wide) {
            WCHAR subw[64], valuew[64];
            MultiByteToWideChar(1252, 0, sub ? sub : "", -1, subw, 64);
            MultiByteToWideChar(1252, 0, value, -1, valuew, 64);
            ret = RegGetValueW(key, sub ? subw : NULL, valuew, flags, &type, with_data ? data : NULL, &size);
        } else {
            ret = RegGetValueA(key, sub, value, flags, &type, with_data ? data : NULL, &size);
        }
        printf("%c-%s ret=%ld type=0x%lx size=%lu data=", wide ? 'W' : 'A', name, ret, type, size);
        for (i = 0; i < 20; i++)
            printf("%02x", data[i]);
        printf("\n");
    }
}

static void views(void)
{
    static const char at[] = "Software\\otw2742rgv";
    static const struct { const char *name; REGSAM sam; } made[] = { { "64", KEY_WOW64_64KEY }, { "32", KEY_WOW64_32KEY } };
    static const struct { const char *name; DWORD flag; } flags[] = { { "none", 0 }, { "64", W64 }, { "32", W32 }, { "both", W64 | W32 } };
    HKEY key[2], plain;
    char line[64];
    int i, j;
    for (i = 0; i < 2; i++) {
        if (RegCreateKeyExA(HKEY_LOCAL_MACHINE, at, 0, NULL, 0, KEY_ALL_ACCESS | made[i].sam, NULL, &key[i], NULL)) {
            printf("no view key\n");
            return;
        }
        RegSetValueExA(key[i], "v", 0, REG_SZ, (const BYTE *)made[i].name, 3);
    }
    if (RegOpenKeyExA(HKEY_LOCAL_MACHINE, at, 0, KEY_READ, &plain))
        return;
    for (j = 0; j < 4; j++) {
        sprintf(line, "view-root-sub-%s", flags[j].name);
        rgv(line, HKEY_LOCAL_MACHINE, at, "v", RRF_RT_ANY | flags[j].flag, 64, 1);
        sprintf(line, "view-plain-nosub-%s", flags[j].name);
        rgv(line, plain, NULL, "v", RRF_RT_ANY | flags[j].flag, 64, 1);
        for (i = 0; i < 2; i++) {
            sprintf(line, "view-key%s-nosub-%s", made[i].name, flags[j].name);
            rgv(line, key[i], NULL, "v", RRF_RT_ANY | flags[j].flag, 64, 1);
        }
    }
    RegCloseKey(plain);
    for (i = 0; i < 2; i++) {
        RegCloseKey(key[i]);
        RegDeleteKeyExA(HKEY_LOCAL_MACHINE, at, made[i].sam, 0);
    }
}

int main(void)
{
    static const char at[] = "Software\\otw2742rgv";
    static const BYTE bytes[16] = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16 };
    static const int lengths[] = { 0, 1, 3, 4, 5, 7, 8, 9, 16 };
    static const struct { const char *name; DWORD flag; } wow[] = { { "64", W64 }, { "32", W32 }, { "both", W64 | W32 } };
    static const struct { const char *name; const char *sub; } subs[] = { { "null", NULL }, { "empty", "" }, { "there", "sub" }, { "missing", "nosuch" } };
    static const struct { const char *name; DWORD flag; } takes[] = {
        { "DWORD", RRF_RT_DWORD }, { "QWORD", RRF_RT_QWORD }, { "DWORD|QWORD", RRF_RT_DWORD | RRF_RT_QWORD },
        { "DWORD|SZ", RRF_RT_DWORD | RRF_RT_REG_SZ }, { "BINARY", RRF_RT_REG_BINARY }, { "REG_DWORD", RRF_RT_REG_DWORD },
    };
    static const struct { const char *name; DWORD flag; } others[] = {
        { "SZ", RRF_RT_REG_SZ }, { "EXPAND_SZ", RRF_RT_REG_EXPAND_SZ }, { "EXPAND_SZ|NOEXPAND", RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND },
        { "SZ|NOEXPAND", RRF_RT_REG_SZ | RRF_NOEXPAND }, { "REG_DWORD", RRF_RT_REG_DWORD }, { "MULTI_SZ", RRF_RT_REG_MULTI_SZ },
        { "0x80", 0x80 }, { "0x8000", 0x8000 }, { "0xff80", 0xFF80 },
    };
    static const char *values[] = { "s", "e", "d", "m" };
    HKEY key, sub;
    DWORD number = 0x01020304;
    char line[96], value[16];
    int i, j;

    if (RegCreateKeyExA(HKEY_CURRENT_USER, at, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL))
        return printf("no key\n");
    RegSetValueExA(key, "s", 0, REG_SZ, (const BYTE *)"key", 4);
    RegSetValueExA(key, "e", 0, REG_EXPAND_SZ, (const BYTE *)"%OTW2742%\\x", 12);
    RegSetValueExA(key, "d", 0, REG_DWORD, (const BYTE *)&number, 4);
    RegSetValueExA(key, "m", 0, REG_MULTI_SZ, (const BYTE *)"a\0bc\0", 6);
    SetEnvironmentVariableA("OTW2742", "expanded");
    for (i = 0; i < 9; i++) {
        sprintf(value, "b%d", lengths[i]);
        RegSetValueExA(key, value, 0, REG_BINARY, bytes, lengths[i]);
    }
    if (RegCreateKeyExA(key, "sub", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL))
        return printf("no sub key\n");
    RegSetValueExA(sub, "s", 0, REG_SZ, (const BYTE *)"sub", 4);

    /* Every bit that is not a type, alone beside RRF_RT_ANY. */
    for (i = 16; i < 32; i++) {
        sprintf(line, "bit-0x%08lx", 1ul << i);
        rgv(line, key, NULL, "s", RRF_RT_ANY | 1ul << i, 64, 1);
        sprintf(line, "bit-sub-0x%08lx", 1ul << i);
        rgv(line, key, "sub", "s", RRF_RT_ANY | 1ul << i, 64, 1);
    }
    rgv("bit-zero-0x00040000", key, NULL, "s", RRF_RT_ANY | RRF_ZEROONFAILURE | 0x40000, 8, 1);
    rgv("bit-missing-0x00040000", key, NULL, "nosuch", RRF_RT_ANY | 0x40000, 64, 1);

    /* The views' flags. */
    for (i = 0; i < 4; i++)
        for (j = 0; j < 3; j++) {
            sprintf(line, "wow-%s-%s", subs[i].name, wow[j].name);
            rgv(line, key, subs[i].sub, "s", RRF_RT_ANY | wow[j].flag, 64, 1);
            sprintf(line, "wow-%s-%s-novalue", subs[i].name, wow[j].name);
            rgv(line, key, subs[i].sub, "nosuch", RRF_RT_ANY | wow[j].flag, 64, 1);
        }
    rgv("wow-null-both-zero", key, NULL, "s", RRF_RT_ANY | RRF_ZEROONFAILURE | W64 | W32, 8, 1);
    rgv("wow-badkey-64", (HKEY)0x1234, NULL, "s", RRF_RT_ANY | W64, 64, 1);
    rgv("wow-badkey-both", (HKEY)0x1234, "sub", "s", RRF_RT_ANY | W64 | W32, 64, 1);

    /* Binary values as numbers. */
    for (i = 0; i < 9; i++)
        for (j = 0; j < 6; j++) {
            sprintf(value, "b%d", lengths[i]);
            sprintf(line, "bin%d-%s", lengths[i], takes[j].name);
            rgv(line, key, NULL, value, takes[j].flag, 64, 1);
            sprintf(line, "bin%d-%s-size", lengths[i], takes[j].name);
            rgv(line, key, NULL, value, takes[j].flag, 0, 0);
            sprintf(line, "bin%d-%s-small", lengths[i], takes[j].name);
            rgv(line, key, NULL, value, takes[j].flag, 2, 1);
        }

    /* Types the flags take and do not, with and without a buffer. */
    for (i = 0; i < 4; i++)
        for (j = 0; j < 9; j++) {
            sprintf(line, "type-%s-%s", values[i], others[j].name);
            rgv(line, key, NULL, values[i], others[j].flag, 64, 1);
            sprintf(line, "type-%s-%s-size", values[i], others[j].name);
            rgv(line, key, NULL, values[i], others[j].flag, 0, 0);
            sprintf(line, "type-%s-%s-small", values[i], others[j].name);
            rgv(line, key, NULL, values[i], others[j].flag, 2, 1);
        }

    RegCloseKey(sub);
    RegDeleteKeyA(key, "sub");
    RegCloseKey(key);
    RegDeleteKeyA(HKEY_CURRENT_USER, at);
    views();
    printf("end\n");
    return 0;
}
