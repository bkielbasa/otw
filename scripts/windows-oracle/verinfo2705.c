/* verinfo2705.c: which bytes of the caller's structure RtlGetVersion,
 * GetVersionExW and GetVersionExA write, for each size it can say it has
 * (#2705: Avalonia hands RtlGetVersion a structure of 148 bytes, its
 * string in char).
 *
 * Each line: function, size said, result (and the last error, 0xdead:
 * none set), then the ranges [from,to) of a 512 byte buffer that changed.
 * The buffer is filled with 0xCC, then with 0x33, so no value hides.
 *
 * cl /nologo /W3 /MT verinfo2705.c
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma warning(disable : 4996)

typedef LONG (WINAPI *rtl_get_version)(void *);

static rtl_get_version get_version;

static LONG call(int which, void *info)
{
    switch (which) {
    case 0: return get_version(info);
    case 1: return GetVersionExW((OSVERSIONINFOW *)info);
    default: return GetVersionExA((OSVERSIONINFOA *)info);
    }
}

int main(void)
{
    static const char *names[] = {"RtlGetVersion", "GetVersionExW", "GetVersionExA"};
    static const DWORD sizes[] = {0, 4, 20, 148, 156, 276, 284, 300};
    static __declspec(align(16)) BYTE info[512];
    int which, i, at, fill;
    get_version = (rtl_get_version)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetVersion");
    for (which = 0; which < 3; which++)
        for (i = 0; i < 8; i++) {
            BYTE changed[513] = {0};
            LONG ret = 0;
            DWORD error = 0;
            for (fill = 0; fill < 2; fill++) {
                BYTE with = fill ? 0x33 : 0xCC;
                memset(info, with, sizeof(info));
                *(DWORD *)info = sizes[i];
                SetLastError(0xdead);
                ret = call(which, info);
                error = GetLastError();
                for (at = 4; at < 512; at++)
                    changed[at] |= info[at] != with;
            }
            printf("%s size=%lu ret=0x%lx gle=%lu size-after=%lu wrote", names[which], sizes[i], ret, error, *(DWORD *)info);
            for (at = 4; at < 512; at++)
                if (changed[at] && !changed[at - 1]) {
                    int end = at;
                    while (changed[end])
                        end++;
                    printf(" %d-%d", at, end);
                }
            printf("\n");
        }
    return 0;
}
