/* SystemParametersInfoW and A's GET actions of 0x1000 and up (#1969),
 * and round 2965 (`spi1969.exe 2965`): the actions after 0x103E and
 * after 0x2026 (including 0x2028, MOZ_SPI_CURSORSIZE), uiParam and
 * SystemParametersInfoForDpi checks, 0x2029, and unknown actions (#2965).
 *
 *   cl /nologo /W3 /MT spi1969.c user32.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")

static void one_ex(const char *tag, UINT action, UINT ui, int ansi)
{
    BYTE buf[64];
    memset(buf, 0xCD, sizeof buf);
    SetLastError(0xDEAD);
    BOOL r = ansi ? SystemParametersInfoA(action, ui, buf, 0) : SystemParametersInfoW(action, ui, buf, 0);
    DWORD err = GetLastError();
    int written = 0;
    for (int i = 0; i < (int)sizeof buf; i++)
        if (buf[i] != 0xCD)
            written = i + 1;
    printf("%s %#06x r=%d err=%lu written=%d dword=%#lx bytes=", tag, action, r, err, written, *(DWORD *)buf);
    for (int i = 0; i < 8; i++)
        printf("%02x", buf[i]);
    printf("\n");
}

static void one(UINT action, int ansi)
{
    one_ex(ansi ? "A" : "W", action, 0, ansi);
}

typedef BOOL(WINAPI *SpiForDpiFn)(UINT, UINT, PVOID, UINT, UINT);
typedef HANDLE(WINAPI *SetDpiCtxFn)(HANDLE);

static int round_2965(void)
{
    printf("ptr=%u\n", (unsigned)sizeof(void *));

    /* 0x1040..0x1060 and 0x2028..0x2040, even, W and A. */
    for (UINT a = 0x1040; a < 0x1060; a += 2)
        one(a, 0);
    for (UINT a = 0x1040; a < 0x1060; a += 2)
        one(a, 1);
    for (UINT a = 0x2028; a < 0x2040; a += 2)
        one(a, 0);
    for (UINT a = 0x2028; a < 0x2040; a += 2)
        one(a, 1);

    /* Scan the rest of 0x1060..0x2000 and 0x2040..0x4000 (even) for any
     * action that returns TRUE, writes anything, or differs in error from
     * 0x3FFE; also probe common cbSize values in case a struct is wanted. */
    static const UINT sizes[] = {0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 64};
    BYTE ref_buf[64];
    memset(ref_buf, 0xCD, sizeof ref_buf);
    SetLastError(0xDEAD);
    BOOL ref_r = SystemParametersInfoW(0x3FFE, 0, ref_buf, 0);
    DWORD ref_err = GetLastError();
    printf("ref 0x3ffe r=%d err=%lu\n", ref_r, ref_err);

    UINT ranges[2][2] = {{0x1040, 0x2000}, {0x2028, 0x4000}};
    for (int rng = 0; rng < 2; rng++) {
        for (UINT a = ranges[rng][0]; a < ranges[rng][1]; a += 2) {
            for (int si = 0; si < (int)(sizeof sizes / sizeof sizes[0]); si++) {
                BYTE buf[64];
                memset(buf, 0xCD, sizeof buf);
                UINT sz = sizes[si];
                if (sz >= 4)
                    *(DWORD *)buf = sz;
                SetLastError(0xDEAD);
                BOOL r = SystemParametersInfoW(a, sz, buf, 0);
                DWORD err = GetLastError();
                int written = 0;
                int start = sz >= 4 ? 4 : 0;
                for (int i = start; i < (int)sizeof buf; i++)
                    if (buf[i] != 0xCD)
                        written = i + 1;
                if (si == 0) {
                    if (a >= (rng == 0 ? 0x1060u : 0x2040u) && (r != ref_r || err != ref_err || written != 0))
                        printf("scan %#06x sz=0 r=%d err=%lu written=%d dword=%#lx\n", a, r, err, written, *(DWORD *)buf);
                } else if (r != 0 || written != 0) {
                    printf("scan_sz %#06x sz=%u r=%d err=%lu written=%d dword0=%#lx dword1=%#lx\n",
                           a, sz, r, err, written, *(DWORD *)buf, *((DWORD *)buf + 1));
                }
            }
        }
    }

    /* NULL pvParam and uiParam=4 for actions from 0x1040..0x1048 and
     * 0x2020..0x2038 (plus 0x2006 for comparison). */
    UINT checks[] = {0x1040, 0x1042, 0x1044, 0x2006, 0x2022, 0x2024, 0x2026, 0x2028, 0x202A, 0x202C, 0x202E, 0x2030};
    for (int i = 0; i < (int)(sizeof checks / sizeof checks[0]); i++) {
        UINT a = checks[i];
        for (int ansi = 0; ansi <= 1; ansi++) {
            SetLastError(0xDEAD);
            BOOL r = ansi ? SystemParametersInfoA(a, 0, NULL, 0) : SystemParametersInfoW(a, 0, NULL, 0);
            printf("null_%s %#06x r=%d err=%lu\n", ansi ? "A" : "W", a, r, GetLastError());
        }
        one_ex("ui4_W", a, 4, 0);
    }

    /* Unknown / out-of-range actions, W and A, with a buffer and with NULL. */
    UINT unknown[] = {0x0000, 0x00FE, 0x00FF, 0x0200, 0x0201, 0x0998, 0x0999, 0x10FE, 0x10FF, 0x20FE, 0x20FF, 0x3000, 0x3001, 0xFFFF, 0xFFFFFFFFu};
    for (int i = 0; i < (int)(sizeof unknown / sizeof unknown[0]); i++) {
        UINT a = unknown[i];
        one_ex("unk_W", a, 0, 0);
        one_ex("unk_A", a, 0, 1);
        SetLastError(0xDEAD);
        BOOL r = SystemParametersInfoW(a, 0, NULL, 0);
        printf("unk_null_W %#06x r=%d err=%lu\n", a, r, GetLastError());
    }

    /* DPI checks: SystemParametersInfoForDpi and per-monitor v2 context. */
    HMODULE u32 = GetModuleHandleA("user32.dll");
    SpiForDpiFn spi_dpi = (SpiForDpiFn)(void *)GetProcAddress(u32, "SystemParametersInfoForDpi");
    SetDpiCtxFn set_ctx = (SetDpiCtxFn)(void *)GetProcAddress(u32, "SetThreadDpiAwarenessContext");
    if (spi_dpi) {
        UINT dpis[] = {96, 144, 192};
        UINT dpi_actions[] = {0x1040, 0x1042, 0x2006, 0x2028, 0x202A, 0x202C, 0x202E, 0x2030};
        for (int ai = 0; ai < (int)(sizeof dpi_actions / sizeof dpi_actions[0]); ai++) {
            for (int di = 0; di < 3; di++) {
                BYTE buf[16];
                memset(buf, 0xCD, sizeof buf);
                SetLastError(0xDEAD);
                BOOL r = spi_dpi(dpi_actions[ai], 0, buf, 0, dpis[di]);
                DWORD err = GetLastError();
                printf("for_dpi %#06x dpi=%u r=%d err=%lu dword=%#lx\n", dpi_actions[ai], dpis[di], r, err, *(DWORD *)buf);
            }
        }
    }
    if (set_ctx) {
        HANDLE old = set_ctx((HANDLE)(LONG_PTR)-4);
        one_ex("pmv2_W", 0x2028, 0, 0);
        set_ctx(old);
    }

    /* Registry: HKCU\Control Panel\Cursors CursorBaseSize. */
    HKEY key;
    if (!RegOpenKeyExW(HKEY_CURRENT_USER, L"Control Panel\\Cursors", 0, KEY_READ, &key)) {
        DWORD type = 0, val = 0xCDCDCDCD, sz = sizeof val;
        LONG rr = RegQueryValueExW(key, L"CursorBaseSize", NULL, &type, (BYTE *)&val, &sz);
        printf("reg CursorBaseSize status=%ld type=%lu sz=%lu val=%#lx\n", rr, type, sz, val);
        RegCloseKey(key);
    } else {
        printf("reg Control Panel\\Cursors open failed\n");
    }

    /* Probe 0x2029 (SET for 0x2028?) at the very end, then restore. */
    DWORD orig = 0xCDCDCDCD;
    BOOL has_orig = SystemParametersInfoW(0x2028, 0, &orig, 0);
    if (has_orig) {
        UINT tries[][2] = {{0, 48}, {48, 0}, {4, 48}, {0, 0}, {0, 16}, {0, 32}, {0, 256}, {0, 1024}};
        for (int i = 0; i < (int)(sizeof tries / sizeof tries[0]); i++) {
            SetLastError(0xDEAD);
            BOOL sr = SystemParametersInfoW(0x2029, tries[i][0], (void *)(ULONG_PTR)tries[i][1], 0);
            DWORD serr = GetLastError();
            DWORD after = 0xCDCDCDCD;
            SystemParametersInfoW(0x2028, 0, &after, 0);
            printf("set_0x2029 ui=%u pv=%u r=%d err=%lu get_0x2028=%#lx\n", tries[i][0], tries[i][1], sr, serr, after);
        }
        SystemParametersInfoW(0x2029, 0, (void *)(ULONG_PTR)orig, 0);
        SystemParametersInfoW(0x2029, (UINT)orig, NULL, 0);
        DWORD restored = 0xCDCDCDCD;
        SystemParametersInfoW(0x2028, 0, &restored, 0);
        printf("restored_0x2028=%#lx (orig=%#lx)\n", restored, orig);
    }

    /* Check odd actions in 0x1041..0x1060 and 0x2029..0x2040 with invalid
     * uiParam=0xDEAD and NULL pvParam so we see which odd numbers are known
     * actions vs unknown (err=1439). */
    for (UINT a = 0x1041; a < 0x1060; a += 2) {
        SetLastError(0xDEAD);
        BOOL r = SystemParametersInfoW(a, 0xDEAD, NULL, 0);
        printf("odd_probe %#06x r=%d err=%lu\n", a, r, GetLastError());
    }
    for (UINT a = 0x2029; a < 0x2040; a += 2) {
        SetLastError(0xDEAD);
        BOOL r = SystemParametersInfoW(a, 0xDEAD, NULL, 0);
        printf("odd_probe %#06x r=%d err=%lu\n", a, r, GetLastError());
    }
    return 0;
}

int main(int argc, char **argv)
{
    if (argc > 1 && strcmp(argv[1], "2965") == 0)
        return round_2965();
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    for (UINT a = 0x1000; a < 0x1040; a += 2)
        one(a, 0);
    for (UINT a = 0x2000; a < 0x2028; a += 2)
        one(a, 0);
    UINT some[] = {0x1022, 0x2006, 0x2022};
    for (int i = 0; i < 3; i++)
        one(some[i], 1);
    for (int i = 0; i < 3; i++) {
        SetLastError(0xDEAD);
        BOOL r = SystemParametersInfoW(some[i], 0, NULL, 0);
        printf("null %#06x r=%d err=%lu\n", some[i], r, GetLastError());
    }
    return 0;
}
