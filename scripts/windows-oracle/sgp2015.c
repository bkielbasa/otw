/* SHELL32's SHGetPathFromIDList without a suffix (#2015): Total Commander
 * 64-bit imports it by that name to expand its %$LOCAL_APPDATA%.
 *
 * Prints:
 *   - whether the exports SHGetPathFromIDList, SHGetPathFromIDListA and
 *     SHGetPathFromIDListW exist, and whether the first is the same
 *     address as the A or the W one;
 *   - what the suffixless one returns and writes for CSIDL_LOCAL_APPDATA
 *     (0x1C) and CSIDL_WINDOWS (0x24) item lists: the return value, the
 *     path's length read as bytes, whether its second byte is 0 (UTF-16)
 *     and whether the path is the A function's for the same list;
 *   - its return value and the buffer's first byte for the desktop's
 *     empty list (CSIDL_DESKTOP is a virtual folder with a path) and for
 *     CSIDL_DRIVES (no path).
 */
#include <windows.h>
#include <shlobj.h>
#include <stdio.h>
#include <string.h>

typedef BOOL(WINAPI *GetPathA)(PCIDLIST_ABSOLUTE, char *);

static void folder(const char *key, int csidl, GetPathA plain, GetPathA ansi) {
    PIDLIST_ABSOLUTE pidl = NULL;
    char got[MAX_PATH * 2], want[MAX_PATH * 2];
    BOOL r, ra;
    HRESULT hr = SHGetSpecialFolderLocation(NULL, csidl, &pidl);
    if (FAILED(hr) || !pidl) {
        printf("%s location=fail hr=0x%08lx\n", key, (unsigned long)hr);
        return;
    }
    memset(got, 0xCC, sizeof got);
    memset(want, 0xCC, sizeof want);
    SetLastError(0xBEEF);
    r = plain(pidl, got);
    ra = ansi(pidl, want);
    printf("%s ret=%d first=0x%02x len=%u second_zero=%d same_as_A=%d A_ret=%d\n", key, r,
           (unsigned char)got[0], r ? (unsigned)strlen(got) : 0, got[1] == 0,
           r && ra && strcmp(got, want) == 0, ra);
    CoTaskMemFree(pidl);
}

int main(void) {
    HMODULE shell = LoadLibraryA("shell32.dll");
    FARPROC plain = GetProcAddress(shell, "SHGetPathFromIDList");
    FARPROC a = GetProcAddress(shell, "SHGetPathFromIDListA");
    FARPROC w = GetProcAddress(shell, "SHGetPathFromIDListW");
    printf("bits=%u\n", (unsigned)(sizeof(void *) * 8));
    printf("export plain=%d A=%d W=%d plain_is_A=%d plain_is_W=%d\n", plain != NULL, a != NULL, w != NULL,
           plain && plain == a, plain && plain == w);
    if (!plain || !a) return 1;
    folder("local_appdata", CSIDL_LOCAL_APPDATA, (GetPathA)plain, (GetPathA)a);
    folder("windows", CSIDL_WINDOWS, (GetPathA)plain, (GetPathA)a);
    folder("desktop", CSIDL_DESKTOP, (GetPathA)plain, (GetPathA)a);
    folder("drives", CSIDL_DRIVES, (GetPathA)plain, (GetPathA)a);
    return 0;
}
