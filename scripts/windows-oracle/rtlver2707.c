/* Which bytes RtlGetVersion and GetVersionExW/A write for each size the
 * caller gives (#2707). Avalonia (ShareX 22) declares the structure with a
 * szCSDVersion of 128 ANSI characters, 148 bytes in all, and keeps it on
 * the stack: what is written past that is the caller's frame.
 *
 * Each call gets a buffer of 0xCC, then once more of 0x33: a byte that is
 * neither in either is written. `FUNCTION SIZE: result=R error=E written
 * FIRST-END ...`, the ranges leaving out what stayed. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma warning(disable : 4996)

typedef LONG (NTAPI *RTLGETVERSION)(void *);
static BYTE filled[2][0x400];

static void one(const char *name, int which, DWORD size)
{
    static const BYTE fills[2] = {0xCC, 0x33};
    LONG result = 0;
    DWORD error = 0;
    int i, start = -1;
    for (i = 0; i < 2; i++) {
        memset(filled[i], fills[i], sizeof filled[i]);
        *(DWORD *)filled[i] = size;
        SetLastError(0);
        if (which == 0)
            result = ((RTLGETVERSION)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetVersion"))(filled[i]);
        else if (which == 1)
            result = GetVersionExW((OSVERSIONINFOW *)filled[i]);
        else
            result = GetVersionExA((OSVERSIONINFOA *)filled[i]);
        error = GetLastError();
    }
    printf("%s %lu: result=%lx error=%lu written", name, size, result, error);
    for (i = 4; i <= (int)sizeof filled[0]; i++) {
        int written = i < (int)sizeof filled[0] && !(filled[0][i] == 0xCC && filled[1][i] == 0x33);
        if (written && start < 0)
            start = i;
        if (!written && start >= 0) {
            printf(" %d-%d", start, i);
            start = -1;
        }
    }
    printf("\n");
}

int main(void)
{
    static const DWORD sizes[] = {0, 20, 148, 156, 275, 276, 277, 283, 284, 285, 400};
    static const char *names[] = {"RtlGetVersion", "GetVersionExW", "GetVersionExA"};
    int f, s;
    for (f = 0; f < 3; f++)
        for (s = 0; s < (int)(sizeof sizes / sizeof *sizes); s++)
            one(names[f], f, sizes[s]);
    return 0;
}
