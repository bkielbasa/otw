/* What Windows answers for calls Sublime Text 4 needs (#1914):
 *
 * - mi-*: GetMenuInfo and SetMenuInfo of a new menu and popup: what a
 *   new one holds, each mask set and read back, MIM_APPLYTOSUBMENUS,
 *   wrong cbSize, NULL, a handle that is no menu.
 * - vol-*: GetVolumeInformationByHandleW of a file and a folder on the
 *   system drive, set beside GetVolumeInformationW of its root (same
 *   or not), small buffers, NULL buffers, an event and no handle.
 *
 * Every line: `NAME ret=VALUE gle=LAST_ERROR` and the fields read back.
 *
 * cl /nologo /W3 /MT api1914.c user32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static void show(const char *label, HMENU menu, DWORD mask, DWORD size) {
    MENUINFO mi;
    BOOL r;
    DWORD e;
    memset(&mi, 0xAB, sizeof mi);
    mi.cbSize = size;
    mi.fMask = mask;
    SetLastError(0xdead);
    r = GetMenuInfo(menu, &mi);
    e = GetLastError();
    printf("%s ret=%d gle=%lu style=%#lx cymax=%lu brush=%s help=%lu data=%#llx\n", label, r, e, mi.dwStyle, mi.cyMax,
        mi.hbrBack == NULL ? "0" : (mi.hbrBack == (HBRUSH)(ULONG_PTR)0xABABABABABABABABull ? "untouched" : (mi.hbrBack == GetStockObject(GRAY_BRUSH) ? "gray" : "other")),
        mi.dwContextHelpID, (unsigned long long)mi.dwMenuData);
}

static void set(const char *label, HMENU menu, DWORD mask, DWORD size) {
    MENUINFO mi;
    BOOL r;
    memset(&mi, 0, sizeof mi);
    mi.cbSize = size;
    mi.fMask = mask;
    mi.dwStyle = MNS_NOCHECK | MNS_NOTIFYBYPOS;
    mi.cyMax = 200;
    mi.hbrBack = (HBRUSH)GetStockObject(GRAY_BRUSH);
    mi.dwContextHelpID = 77;
    mi.dwMenuData = 0x1234;
    SetLastError(0xdead);
    r = SetMenuInfo(menu, &mi);
    printf("%s ret=%d gle=%lu\n", label, r, GetLastError());
}

static void vol(const char *label, HANDLE h, DWORD namesize, DWORD fssize, int nulls) {
    WCHAR name[64], fs[64];
    DWORD serial = 0xAAAA, maxlen = 0xAAAA, flags = 0xAAAA;
    BOOL r;
    DWORD e;
    lstrcpyW(name, L"untouched");
    lstrcpyW(fs, L"untouched");
    SetLastError(0xdead);
    if (nulls) r = GetVolumeInformationByHandleW(h, NULL, 0, NULL, NULL, NULL, NULL, 0);
    else r = GetVolumeInformationByHandleW(h, name, namesize, &serial, &maxlen, &flags, fs, fssize);
    e = GetLastError();
    printf("%s ret=%d gle=%lu name=%ls fs=%ls maxlen=%lu\n", label, r, e, name, fs, maxlen);
}

int main(void) {
    HMENU menu = CreateMenu(), popup = CreatePopupMenu(), sub = CreatePopupMenu();
    WCHAR rname[64], rfs[64], dir[MAX_PATH], file[MAX_PATH];
    DWORD rserial = 0, rmax = 0, rflags = 0, serial = 0, maxlen = 0, flags = 0;
    WCHAR name[64], fs[64];
    HANDLE h, folder, event;
    AppendMenuW(popup, MF_POPUP, (UINT_PTR)sub, L"sub");
    show("mi-new-menu", menu, MIM_STYLE | MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA, sizeof(MENUINFO));
    show("mi-new-popup", popup, MIM_STYLE | MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA, sizeof(MENUINFO));
    show("mi-new-nomask", popup, 0, sizeof(MENUINFO));
    set("mi-set-style", popup, MIM_STYLE, sizeof(MENUINFO));
    show("mi-get-all", popup, MIM_STYLE | MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA, sizeof(MENUINFO));
    set("mi-set-rest", popup, MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA, sizeof(MENUINFO));
    show("mi-get-all2", popup, MIM_STYLE | MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA, sizeof(MENUINFO));
    show("mi-get-style-only", popup, MIM_STYLE, sizeof(MENUINFO));
    show("mi-get-help-only", popup, MIM_HELPID, sizeof(MENUINFO));
    show("mi-sub-before", sub, MIM_STYLE | MIM_BACKGROUND, sizeof(MENUINFO));
    set("mi-set-apply", popup, MIM_STYLE | MIM_BACKGROUND | MIM_APPLYTOSUBMENUS, sizeof(MENUINFO));
    show("mi-sub-after", sub, MIM_STYLE | MIM_BACKGROUND | MIM_HELPID, sizeof(MENUINFO));
    set("mi-set-size0", popup, MIM_STYLE, 0);
    set("mi-set-size-big", popup, MIM_STYLE, sizeof(MENUINFO) + 4);
    set("mi-set-size-small", popup, MIM_STYLE, sizeof(MENUINFO) - 4);
    show("mi-get-size0", popup, MIM_STYLE, 0);
    show("mi-get-size-big", popup, MIM_STYLE, sizeof(MENUINFO) + 4);
    set("mi-set-badmenu", (HMENU)(ULONG_PTR)0x1234, MIM_STYLE, sizeof(MENUINFO));
    show("mi-get-badmenu", (HMENU)(ULONG_PTR)0x1234, MIM_STYLE, sizeof(MENUINFO));
    set("mi-set-badmask", popup, 0x40, sizeof(MENUINFO));
    SetLastError(0xdead);
    printf("mi-set-null ret=%d gle=%lu\n", SetMenuInfo(popup, NULL), GetLastError());
    SetLastError(0xdead);
    printf("mi-get-null ret=%d gle=%lu\n", GetMenuInfo(popup, NULL), GetLastError());

    GetTempPathW(MAX_PATH, dir);
    lstrcpyW(file, dir);
    lstrcatW(file, L"api1914.txt");
    h = CreateFileW(file, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL);
    folder = CreateFileW(dir, GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    event = CreateEventW(NULL, TRUE, FALSE, NULL);
    {
        WCHAR root[4] = {dir[0], L':', L'\\', 0};
        GetVolumeInformationW(root, rname, 64, &rserial, &rmax, &rflags, rfs, 64);
    }
    SetLastError(0xdead);
    printf("vol-file-same ret=%d gle=%lu", GetVolumeInformationByHandleW(h, name, 64, &serial, &maxlen, &flags, fs, 64), GetLastError());
    printf(" name=%d serial=%d max=%d flags=%d fs=%d\n", !lstrcmpW(name, rname), serial == rserial, maxlen == rmax, flags == rflags, !lstrcmpW(fs, rfs));
    vol("vol-file", h, 64, 64, 0);
    vol("vol-folder", folder, 64, 64, 0);
    vol("vol-file-nulls", h, 0, 0, 1);
    vol("vol-file-fs-small", h, 64, 2, 0);
    vol("vol-file-fs-exact", h, 64, (DWORD)lstrlenW(rfs), 0);
    vol("vol-file-fs-fit", h, 64, (DWORD)lstrlenW(rfs) + 1, 0);
    vol("vol-event", event, 64, 64, 0);
    vol("vol-invalid", INVALID_HANDLE_VALUE, 64, 64, 0);
    vol("vol-null", NULL, 64, 64, 0);
    CloseHandle(h);
    DeleteFileW(file);
    return 0;
}
