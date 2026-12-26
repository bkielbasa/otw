/* What Windows answers where programs crashed on OTW in a second round
 * of #2261 (and #2338): the handle functions on a window station's and a
 * desktop's handle, open and closed; where AppendMenu and InsertMenu put
 * an item in a menu that ends in a system-bitmap item, and what
 * GetMenuItemInfo then says; PrivateExtractIcons of a bare file name, an
 * empty name, a file that is no icon file and an .ico file; the name a
 * dialog's control gets in its CREATESTRUCT when its title is a resource
 * ordinal; the functions programs look up by name
 * (GetCurrentInputMessageSource, GetMouseMovePointsEx,
 * LoadKeyboardLayoutEx, the DPI awareness ones, MirrorRgn,
 * InternalGetWindowIcon, SetProcessLaunchForegroundPolicy); and
 * SetupDiGetDevicePropertyW.
 *
 * Each line is `section case: values`. Handles and pointers are never
 * printed, only whether they are NULL or equal to another.
 *
 * cl /nologo /W3 /MT gui2261b.c   (x64 and x86); gui2261b SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <setupapi.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "setupapi.lib")

static HMODULE gdi32, user32, ntdll;

#define MARK 0xdeadbeef

/* ---- handles: a window station's and a desktop's ---- */

typedef LONG (WINAPI *QueryObject)(HANDLE, int, void *, ULONG, ULONG *);

static void describe(const char *what, HANDLE h)
{
    QueryObject query = (QueryObject)GetProcAddress(ntdll, "NtQueryObject");
    DWORD flags = MARK, err, type;
    BOOL ok;
    LONG status;
    ULONG len;
    union { ULONG words[32]; WCHAR text[600]; } buf;

    SetLastError(MARK);
    ok = GetHandleInformation(h, &flags);
    err = GetLastError();
    printf("handles %s GetHandleInformation: ok=%d flags=%#lx err=%lu\n", what, ok, flags, ok ? 0 : err);
    SetLastError(MARK);
    type = GetFileType(h);
    printf("handles %s GetFileType: %lu err=%lu\n", what, type, GetLastError() == MARK ? 0 : GetLastError());
    SetLastError(MARK);
    type = WaitForSingleObject(h, 0);
    printf("handles %s WaitForSingleObject: %#lx err=%lu\n", what, type, GetLastError() == MARK ? 0 : GetLastError());
    if (!query) return;
    memset(&buf, 0, sizeof buf);
    len = MARK;
    status = query(h, 0, &buf, 56, &len);
    printf("handles %s NtQueryObject basic: status=%#lx len=%#lx attributes=%#lx access=%#lx\n", what, status, len, buf.words[0], buf.words[1]);
    memset(&buf, 0, sizeof buf);
    len = MARK;
    status = query(h, 1, &buf, sizeof buf, &len);
    if (status == 0) {
        USHORT chars = *(USHORT *)&buf / 2;
        WCHAR *text = *(WCHAR **)((char *)&buf + sizeof(void *));
        printf("handles %s NtQueryObject name: status=0 chars=%u text=%.*ls\n", what, chars, (int)chars, text ? text : L"");
    } else {
        printf("handles %s NtQueryObject name: status=%#lx len=%#lx\n", what, status, len);
    }
    memset(&buf, 0, sizeof buf);
    len = MARK;
    status = query(h, 1, &buf, 4, &len);
    printf("handles %s NtQueryObject name in 4 bytes: status=%#lx len_given=%d\n", what, status, len != MARK && len != 0);
    memset(&buf, 0, sizeof buf);
    len = MARK;
    status = query(h, 2, &buf, sizeof buf, &len);
    if (status == 0) {
        USHORT chars = *(USHORT *)&buf / 2;
        WCHAR *text = *(WCHAR **)((char *)&buf + sizeof(void *));
        printf("handles %s NtQueryObject type: status=0 text=%.*ls\n", what, (int)chars, text ? text : L"");
    } else {
        printf("handles %s NtQueryObject type: status=%#lx\n", what, status);
    }
}

static void try_call(const char *what, const char *call, BOOL ok)
{
    DWORD err = GetLastError();
    printf("handles %s %s: ok=%d err=%lu\n", what, call, ok, ok ? 0 : err);
}

static BOOL close_handle(HANDLE h)
{
    BOOL ok = FALSE;
    DWORD err;
    __try {
        SetLastError(MARK);
        ok = CloseHandle(h);
        err = GetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("handles (CloseHandle raised %#lx)\n", GetExceptionCode());
        err = MARK;
    }
    SetLastError(err);
    return ok;
}

static void handles(const char *which)
{
    HANDLE dup;
    BOOL ok;
    if (!strcmp(which, "handles-station")) {
        HWINSTA ws = GetProcessWindowStation();
        describe("process station", ws);
        SetLastError(MARK);
        ok = DuplicateHandle(GetCurrentProcess(), ws, GetCurrentProcess(), &dup, 0, TRUE, DUPLICATE_SAME_ACCESS);
        try_call("process station", "DuplicateHandle inheritable", ok);
        if (ok) {
            describe("process station's copy", dup);
            SetLastError(MARK);
            try_call("process station's copy", "SetHandleInformation(INHERIT off)", SetHandleInformation(dup, HANDLE_FLAG_INHERIT, 0));
            describe("process station's copy, inherit off", dup);
            try_call("process station's copy", "CloseHandle", close_handle(dup));
            describe("process station's copy, closed", dup);
            SetLastError(MARK);
            try_call("process station's copy, closed", "SetHandleInformation", SetHandleInformation(dup, HANDLE_FLAG_INHERIT, 1));
            SetLastError(MARK);
            try_call("process station's copy, closed", "CloseWindowStation", CloseWindowStation((HWINSTA)dup));
            try_call("process station's copy, closed", "CloseHandle", close_handle(dup));
        }
        SetLastError(MARK);
        try_call("process station", "SetHandleInformation(INHERIT on)", SetHandleInformation(ws, HANDLE_FLAG_INHERIT, 1));
        describe("process station, inherit on", ws);
        SetLastError(MARK);
        try_call("process station", "CloseWindowStation", CloseWindowStation(ws));
        try_call("process station", "CloseHandle", close_handle(ws));
        describe("process station, after the closes", ws);
        printf("handles process station: same after=%d\n", GetProcessWindowStation() == ws);
    } else if (!strcmp(which, "handles-desktop")) {
        HDESK dk = GetThreadDesktop(GetCurrentThreadId());
        describe("thread desktop", dk);
        SetLastError(MARK);
        try_call("thread desktop", "CloseDesktop", CloseDesktop(dk));
        try_call("thread desktop", "CloseHandle", close_handle(dk));
        describe("thread desktop, after the closes", dk);
        printf("handles thread desktop: same after=%d\n", GetThreadDesktop(GetCurrentThreadId()) == dk);
    } else {
        HWINSTA made, opened;
        HDESK desk, desk2;
        SetLastError(MARK);
        made = CreateWindowStationA("gui2261b_station", 0, WINSTA_ALL_ACCESS, NULL);
        printf("handles new station: made=%d err=%lu\n", made != NULL, made ? 0 : GetLastError());
        if (made) {
            describe("new station", made);
            SetLastError(MARK);
            try_call("new station", "SetHandleInformation(PROTECT on)", SetHandleInformation(made, HANDLE_FLAG_PROTECT_FROM_CLOSE, HANDLE_FLAG_PROTECT_FROM_CLOSE));
            describe("new station, protected", made);
            SetLastError(MARK);
            try_call("new station, protected", "CloseWindowStation", CloseWindowStation(made));
            try_call("new station, protected", "CloseHandle", close_handle(made));
            SetLastError(MARK);
            try_call("new station", "SetHandleInformation(PROTECT off)", SetHandleInformation(made, HANDLE_FLAG_PROTECT_FROM_CLOSE, 0));
            SetLastError(MARK);
            try_call("new station", "CloseWindowStation", CloseWindowStation(made));
            describe("new station, closed by CloseWindowStation", made);
            SetLastError(MARK);
            try_call("new station, closed", "CloseWindowStation again", CloseWindowStation(made));
            try_call("new station, closed", "CloseHandle", close_handle(made));
        }
        SetLastError(MARK);
        made = CreateWindowStationA("gui2261b_station2", 0, WINSTA_ALL_ACCESS, NULL);
        if (made) {
            try_call("second new station", "CloseHandle", close_handle(made));
            describe("second new station, closed by CloseHandle", made);
            SetLastError(MARK);
            try_call("second new station, closed", "CloseWindowStation", CloseWindowStation(made));
        }
        SetLastError(MARK);
        opened = OpenWindowStationA("WinSta0", FALSE, WINSTA_ENUMDESKTOPS | WINSTA_READATTRIBUTES);
        printf("handles opened WinSta0: opened=%d err=%lu same as process's=%d\n", opened != NULL, opened ? 0 : GetLastError(), opened == GetProcessWindowStation());
        if (opened) {
            describe("opened WinSta0", opened);
            try_call("opened WinSta0", "CloseHandle", close_handle(opened));
            describe("opened WinSta0, closed", opened);
        }
        SetLastError(MARK);
        desk = CreateDesktopA("gui2261b_desktop", NULL, NULL, 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS, NULL);
        printf("handles new desktop: made=%d err=%lu\n", desk != NULL, desk ? 0 : GetLastError());
        if (desk) {
            describe("new desktop", desk);
            SetLastError(MARK);
            try_call("new desktop", "CloseDesktop", CloseDesktop(desk));
            describe("new desktop, closed by CloseDesktop", desk);
            SetLastError(MARK);
            try_call("new desktop, closed", "CloseDesktop again", CloseDesktop(desk));
            try_call("new desktop, closed", "CloseHandle", close_handle(desk));
        }
        SetLastError(MARK);
        desk2 = CreateDesktopA("gui2261b_desktop2", NULL, NULL, 0, DESKTOP_CREATEWINDOW, NULL);
        if (desk2) {
            try_call("second new desktop", "CloseHandle", close_handle(desk2));
            describe("second new desktop, closed by CloseHandle", desk2);
        }
        describe("a value never a handle", (HANDLE)(ULONG_PTR)0x7ffc);
        describe("NULL", NULL);
    }
}

/* ---- menu: an item added to a menu that ends in a system-bitmap item ---- */

static HBITMAP real_bitmap;
static char text_two[] = "two";

static const char *bitmap_name(ULONG_PTR value, char *buf)
{
    if (value == (ULONG_PTR)real_bitmap) return "real";
    if (value == (ULONG_PTR)text_two) return "text-pointer";
    sprintf(buf, "%Id", (LONG_PTR)value);
    return buf;
}

static void dump_menu(const char *what, HMENU menu)
{
    int i, n = GetMenuItemCount(menu);
    printf("menu %s: %d items\n", what, n);
    for (i = 0; i < n; i++) {
        MENUITEMINFOA mi;
        char text[64], num[32], num2[32];
        BOOL ok;
        memset(&mi, 0, sizeof mi);
        memset(text, 0, sizeof text);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_BITMAP | MIIM_STRING;
        mi.dwTypeData = text;
        mi.cch = sizeof text;
        ok = GetMenuItemInfoA(menu, i, TRUE, &mi);
        printf("menu %s item %d by parts: ok=%d fType=%#x fState=%#x wID=%#x hbmpItem=%s text=\"%s\" cch=%u\n", what, i, ok, mi.fType, mi.fState, mi.wID,
               bitmap_name((ULONG_PTR)mi.hbmpItem, num), text, mi.cch);
        memset(&mi, 0, sizeof mi);
        memset(text, 0, sizeof text);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_TYPE | MIIM_ID;
        mi.dwTypeData = text;
        mi.cch = sizeof text;
        ok = GetMenuItemInfoA(menu, i, TRUE, &mi);
        printf("menu %s item %d by MIIM_TYPE: ok=%d fType=%#x wID=%#x dwTypeData=%s text=\"%s\" cch=%u hbmpItem=%s\n", what, i, ok, mi.fType, mi.wID,
               mi.dwTypeData == text ? "buffer" : bitmap_name((ULONG_PTR)mi.dwTypeData, num), text, mi.cch, bitmap_name((ULONG_PTR)mi.hbmpItem, num2));
        memset(text, 0, sizeof text);
        ok = GetMenuStringA(menu, i, text, sizeof text, MF_BYPOSITION);
        printf("menu %s item %d: state=%#x string=%d \"%s\"\n", what, i, GetMenuState(menu, i, MF_BYPOSITION), ok, text);
    }
}

static void menu_case(const char *what, BOOL popup, UINT flags2, UINT id2, ULONG_PTR item2, UINT flags3)
{
    HMENU menu = popup ? CreatePopupMenu() : CreateMenu();
    BOOL a, b, c;
    a = AppendMenuA(menu, MF_STRING, 1, "one");
    b = AppendMenuA(menu, flags2, id2, (LPCSTR)item2);
    c = AppendMenuA(menu, flags3, 2, text_two);
    printf("menu %s: appended %d %d %d\n", what, a, b, c);
    dump_menu(what, menu);
    DestroyMenu(menu);
}

static void menus(void)
{
    static const int magic[] = { 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, -1 };
    char what[96];
    HMENU menu;
    MENUITEMINFOA mi;
    int i;

    real_bitmap = CreateBitmap(8, 8, 1, 1, NULL);
    menu_case("bar, right-justified system bitmap SC_CLOSE, then right-justified text", FALSE, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, 1, MF_RIGHTJUSTIFY);
    menu_case("bar, right-justified system bitmap SC_CLOSE, then text", FALSE, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, 1, MF_STRING);
    menu_case("popup, right-justified system bitmap SC_CLOSE, then text", TRUE, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, 1, MF_STRING);
    menu_case("bar, right-justified system bitmap id 100, then text", FALSE, MF_BITMAP | MF_RIGHTJUSTIFY, 100, 1, MF_STRING);
    menu_case("bar, right-justified real bitmap SC_CLOSE, then text", FALSE, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, (ULONG_PTR)real_bitmap, MF_STRING);
    menu_case("bar, right-justified text SC_CLOSE, then text", FALSE, MF_STRING | MF_RIGHTJUSTIFY, SC_CLOSE, (ULONG_PTR)"close", MF_STRING);
    for (i = 0; i < (int)(sizeof magic / sizeof magic[0]); i++) {
        sprintf(what, "bar, bitmap %d SC_CLOSE, then text", magic[i]);
        menu_case(what, FALSE, MF_BITMAP, SC_CLOSE, (ULONG_PTR)(LONG_PTR)magic[i], MF_STRING);
        sprintf(what, "bar, bitmap %d SC_RESTORE, then text", magic[i]);
        menu_case(what, FALSE, MF_BITMAP, SC_RESTORE, (ULONG_PTR)(LONG_PTR)magic[i], MF_STRING);
        sprintf(what, "bar, bitmap %d id 100, then text", magic[i]);
        menu_case(what, FALSE, MF_BITMAP, 100, (ULONG_PTR)(LONG_PTR)magic[i], MF_STRING);
    }

    /* The other ways of adding after such an item. */
    menu = CreateMenu();
    AppendMenuA(menu, MF_STRING, 1, "one");
    AppendMenuA(menu, MF_BITMAP | MF_RIGHTJUSTIFY, SC_CLOSE, (LPCSTR)1);
    printf("menu inserts: InsertMenu(-1)=%d\n", InsertMenuA(menu, (UINT)-1, MF_BYPOSITION | MF_STRING, 10, "at -1"));
    printf("menu inserts: InsertMenu(2)=%d\n", InsertMenuA(menu, 2, MF_BYPOSITION | MF_STRING, 11, "at 2"));
    printf("menu inserts: InsertMenu(99)=%d\n", InsertMenuA(menu, 99, MF_BYPOSITION | MF_STRING, 12, "at 99"));
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_ID | MIIM_STRING;
    mi.wID = 13;
    mi.dwTypeData = "info at 99";
    printf("menu inserts: InsertMenuItem(99)=%d\n", InsertMenuItemA(menu, 99, TRUE, &mi));
    printf("menu inserts: Append real bitmap=%d\n", AppendMenuA(menu, MF_BITMAP, 14, (LPCSTR)real_bitmap));
    printf("menu inserts: Append separator=%d\n", AppendMenuA(menu, MF_SEPARATOR, 0, NULL));
    dump_menu("inserts", menu);
    DestroyMenu(menu);

    /* Several such items, and one that is first. */
    menu = CreateMenu();
    AppendMenuA(menu, MF_BITMAP, SC_CLOSE, (LPCSTR)1);
    AppendMenuA(menu, MF_STRING, 1, "one");
    AppendMenuA(menu, MF_BITMAP, SC_RESTORE, (LPCSTR)2);
    AppendMenuA(menu, MF_BITMAP, SC_MINIMIZE, (LPCSTR)3);
    AppendMenuA(menu, MF_STRING, 2, text_two);
    AppendMenuA(menu, MF_BITMAP, SC_CLOSE, (LPCSTR)5);
    AppendMenuA(menu, MF_STRING, 3, "three");
    dump_menu("several", menu);
    DestroyMenu(menu);

    /* An item made such an item later. */
    menu = CreateMenu();
    AppendMenuA(menu, MF_STRING, 1, "one");
    AppendMenuA(menu, MF_STRING, SC_CLOSE, "close");
    printf("menu modified: ModifyMenu=%d\n", ModifyMenuA(menu, 1, MF_BYPOSITION | MF_BITMAP, SC_CLOSE, (LPCSTR)1));
    AppendMenuA(menu, MF_STRING, 2, text_two);
    dump_menu("modified", menu);
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_BITMAP;
    mi.hbmpItem = (HBITMAP)1;
    printf("menu modified: SetMenuItemInfo(last, hbmpItem 1)=%d\n", SetMenuItemInfoA(menu, 2, TRUE, &mi));
    AppendMenuA(menu, MF_STRING, 3, "three");
    dump_menu("modified, then the last given a system bitmap", menu);
    DestroyMenu(menu);
}

/* ---- icons: PrivateExtractIcons ---- */

static void write_file(const char *name, const void *data, DWORD size)
{
    DWORD done;
    HANDLE f = CreateFileA(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, data, size, &done, NULL);
    CloseHandle(f);
}

/* An .ico file of one or two images: 16x16 and 32x32, 32 bits a pixel. */
static DWORD make_ico(BYTE *out, int images)
{
    static const int sizes[] = { 16, 32 };
    DWORD at = 6 + 16 * images;
    int i;
    memset(out, 0, at);
    out[2] = 1;
    out[4] = (BYTE)images;
    for (i = 0; i < images; i++) {
        int n = sizes[i];
        DWORD xor_bytes = n * n * 4, and_bytes = n * ((n + 31) / 32 * 4), bytes = 40 + xor_bytes + and_bytes;
        BYTE *entry = out + 6 + 16 * i;
        BITMAPINFOHEADER *bih = (BITMAPINFOHEADER *)(out + at);
        entry[0] = (BYTE)n;
        entry[1] = (BYTE)n;
        entry[4] = 1;
        entry[6] = 32;
        memcpy(entry + 8, &bytes, 4);
        memcpy(entry + 12, &at, 4);
        memset(bih, 0, bytes);
        bih->biSize = 40;
        bih->biWidth = n;
        bih->biHeight = 2 * n;
        bih->biPlanes = 1;
        bih->biBitCount = 32;
        memset(out + at + 40, 0xff, xor_bytes);
        at += bytes;
    }
    return at;
}

static void icons_case(const char *what, const char *file, int index, int cx, int cy, int room, BOOL with_ids, UINT count, UINT flags)
{
    HICON icons[8];
    UINT ids[8], ret, i;
    DWORD err;
    for (i = 0; i < 8; i++) {
        icons[i] = (HICON)(ULONG_PTR)MARK;
        ids[i] = MARK;
    }
    SetLastError(MARK);
    ret = PrivateExtractIconsA(file, index, cx, cy, room ? icons : NULL, with_ids ? ids : NULL, count, flags);
    err = GetLastError();
    printf("icons %s: ret=%d err=%lu", what, (int)ret, err == MARK ? 0 : err);
    for (i = 0; i < (UINT)room; i++) {
        ICONINFO info;
        if (icons[i] == (HICON)(ULONG_PTR)MARK) {
            printf(" [%u untouched", i);
        } else if (!icons[i]) {
            printf(" [%u NULL", i);
        } else if (GetIconInfo(icons[i], &info)) {
            BITMAP bm;
            memset(&bm, 0, sizeof bm);
            GetObjectA(info.hbmColor ? info.hbmColor : info.hbmMask, sizeof bm, &bm);
            printf(" [%u icon %ldx%ld", i, bm.bmWidth, bm.bmHeight);
            if (info.hbmColor) DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            DestroyIcon(icons[i]);
        } else {
            printf(" [%u not an icon", i);
        }
        if (with_ids) {
            if (ids[i] == MARK) printf(" id untouched]");
            else printf(" id %u]", ids[i]);
        } else {
            printf("]");
        }
    }
    printf("\n");
}

static void icons(void)
{
    static BYTE ico[8192];
    char dir[MAX_PATH], own[MAX_PATH], full[MAX_PATH];
    DWORD size;
    WCHAR wide[MAX_PATH];
    UINT ret;

    GetTempPathA(sizeof dir, dir);
    strcat(dir, "gui2261b");
    CreateDirectoryA(dir, NULL);
    SetCurrentDirectoryA(dir);
    size = make_ico(ico, 1);
    write_file("one.ico", ico, size);
    size = make_ico(ico, 2);
    write_file("two.ico", ico, size);
    write_file("text.txt", "just text\r\n", 11);
    write_file("empty.ico", "", 0);
    write_file("noext", ico, size);
    GetModuleFileNameA(NULL, own, sizeof own);
    sprintf(full, "%s\\two.ico", dir);

    icons_case("empty name, 1 wanted", "", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("empty name, count", "", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("missing file, 1 wanted", "gui2261b-nosuch.exe", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("missing file, count", "gui2261b-nosuch.exe", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("missing folder, count", "Q:\\nosuch\\x.exe", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("bare notepad.exe, no array, count 1", "notepad.exe", 0, 16, 16, 0, FALSE, 1, 0);
    icons_case("bare notepad.exe, array, no ids", "notepad.exe", 0, 16, 16, 1, FALSE, 1, 0);
    icons_case("bare notepad.exe, array and ids", "notepad.exe", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("bare notepad.exe, count", "notepad.exe", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("bare regedit.exe (Windows folder), count is positive", "regedit.exe", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("bare shell32.dll, count 0 with array", "shell32.dll", 0, 16, 16, 3, TRUE, 0, 0);
    icons_case("bare shell32.dll, 3 wanted", "shell32.dll", 0, 16, 16, 3, TRUE, 3, 0);
    icons_case("bare shell32.dll, two sizes, 4 wanted", "shell32.dll", 4, MAKELONG(32, 16), MAKELONG(32, 16), 4, TRUE, 4, 0);
    ret = PrivateExtractIconsA("shell32.dll", 0, 16, 16, NULL, NULL, 0, 0);
    printf("icons bare shell32.dll, count: more than 100=%d\n", (int)ret > 100);
    ret = PrivateExtractIconsA("shell32.dll", 4, MAKELONG(32, 16), MAKELONG(32, 16), NULL, NULL, 256, 0);
    printf("icons bare shell32.dll from 4, two sizes, no array, 256: more than 100=%d\n", (int)ret > 100);
    icons_case("own program (no icons), 1 wanted", own, 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("own program (no icons), count", own, 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("text file, 1 wanted", "text.txt", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("text file, count", "text.txt", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("empty file, count", "empty.ico", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("empty file, 1 wanted", "empty.ico", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("one.ico, count", "one.ico", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("one.ico, 1 wanted at 16", "one.ico", 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("one.ico, 1 wanted at 48", "one.ico", 0, 48, 48, 1, TRUE, 1, 0);
    icons_case("one.ico, 1 wanted at 0", "one.ico", 0, 0, 0, 1, TRUE, 1, 0);
    icons_case("one.ico, 3 wanted", "one.ico", 0, 16, 16, 3, TRUE, 3, 0);
    icons_case("one.ico, index 1", "one.ico", 1, 16, 16, 1, TRUE, 1, 0);
    icons_case("one.ico, index -1", "one.ico", -1, 16, 16, 1, TRUE, 1, 0);
    icons_case("one.ico, two sizes, 2 wanted", "one.ico", 0, MAKELONG(32, 16), MAKELONG(32, 16), 2, TRUE, 2, 0);
    icons_case("one.ico, two sizes, 1 wanted", "one.ico", 0, MAKELONG(32, 16), MAKELONG(32, 16), 2, TRUE, 1, 0);
    icons_case("one.ico, count 0 with array", "one.ico", 0, 16, 16, 1, TRUE, 0, 0);
    icons_case("two.ico, count", "two.ico", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("two.ico, 1 wanted at 32", "two.ico", 0, 32, 32, 1, TRUE, 1, 0);
    icons_case("two.ico, 3 wanted at 16", "two.ico", 0, 16, 16, 3, TRUE, 3, 0);
    icons_case("two.ico by its whole path, 1 wanted", full, 0, 16, 16, 1, TRUE, 1, 0);
    icons_case("icon data in a file of no extension, count", "noext", 0, 16, 16, 0, FALSE, 0, 0);
    icons_case("icon data in a file of no extension, 1 wanted", "noext", 0, 16, 16, 1, TRUE, 1, 0);
    MultiByteToWideChar(CP_ACP, 0, "notepad.exe", -1, wide, MAX_PATH);
    ret = PrivateExtractIconsW(wide, 0, 16, 16, NULL, NULL, 0, 0);
    printf("icons W bare notepad.exe, count: positive=%d\n", (int)ret > 0);
    ret = PrivateExtractIconsW(L"", 0, 16, 16, NULL, NULL, 0, 0);
    printf("icons W empty name, count: ret=%d\n", (int)ret);
    {
        HMODULE shell32 = LoadLibraryA("shell32.dll");
        typedef UINT (WINAPI *ExtractEx)(LPCSTR, int, HICON *, HICON *, UINT);
        ExtractEx extract = (ExtractEx)GetProcAddress(shell32, "ExtractIconExA");
        if (extract) {
            printf("icons ExtractIconEx bare notepad.exe, count: positive=%d\n", (int)extract("notepad.exe", -1, NULL, NULL, 0) > 0);
            printf("icons ExtractIconEx missing file, count: %d\n", (int)extract("gui2261b-nosuch.exe", -1, NULL, NULL, 0));
            printf("icons ExtractIconEx empty name, count: %d\n", (int)extract("", -1, NULL, NULL, 0));
            printf("icons ExtractIconEx one.ico, count: %d\n", (int)extract("one.ico", -1, NULL, NULL, 0));
        }
    }
    DeleteFileA("one.ico");
    DeleteFileA("two.ico");
    DeleteFileA("text.txt");
    DeleteFileA("empty.ico");
    DeleteFileA("noext");
    SetCurrentDirectoryA("..");
    RemoveDirectoryA(dir);
}

/* ---- dlgname: a control's name in its CREATESTRUCT ---- */

static WNDPROC old_static_a, old_button_a, old_static_w, old_button_w;
static const char *dlg_what = "";

static void show_name(const char *kind, HWND w, UINT msg, const void *name, BOOL wide)
{
    const BYTE *p = (const BYTE *)name;
    int id = GetDlgCtrlID(w), i;
    printf("dlgname %s %s id %d %s: lpszName ", dlg_what, kind, id, msg == WM_NCCREATE ? "WM_NCCREATE" : "WM_CREATE");
    if (!p) {
        printf("NULL\n");
        return;
    }
    if (IsBadReadPtr(p, 8)) {
        printf("unreadable\n");
        return;
    }
    printf("bytes");
    for (i = 0; i < 8; i++) {
        printf(" %02x", p[i]);
        if (wide ? (i % 2 == 1 && !p[i] && !p[i - 1]) : !p[i]) break;
    }
    printf("\n");
}

/* The class in a CREATESTRUCT: an atom or a name. */
static void show_class(const char *kind, HWND w, const void *name, BOOL wide)
{
    const BYTE *p = (const BYTE *)name;
    int id = GetDlgCtrlID(w), i;
    printf("dlgname %s %s id %d WM_NCCREATE: lpszClass ", dlg_what, kind, id);
    if (!p) {
        printf("NULL\n");
    } else if ((ULONG_PTR)p < 0x10000) {
        printf("an atom, %s\n", (ULONG_PTR)p == 0x8002 ? "0x8002" : (ULONG_PTR)p >= 0xc000 ? "a registered class's" : "another");
    } else if (IsBadReadPtr(p, 16)) {
        printf("unreadable\n");
    } else {
        printf("bytes");
        for (i = 0; i < 16; i++) {
            printf(" %02x", p[i]);
            if (wide ? (i % 2 == 1 && !p[i] && !p[i - 1]) : !p[i]) break;
        }
        printf("\n");
    }
}

static LRESULT CALLBACK static_a(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE) show_class("static", w, ((CREATESTRUCTA *)lp)->lpszClass, FALSE);
    if (msg == WM_NCCREATE || msg == WM_CREATE) show_name("static", w, msg, ((CREATESTRUCTA *)lp)->lpszName, FALSE);
    return CallWindowProcA(old_static_a, w, msg, wp, lp);
}

static LRESULT CALLBACK button_a(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE || msg == WM_CREATE) show_name("button", w, msg, ((CREATESTRUCTA *)lp)->lpszName, FALSE);
    return CallWindowProcA(old_button_a, w, msg, wp, lp);
}

static LRESULT CALLBACK static_w(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE) show_class("static", w, ((CREATESTRUCTW *)lp)->lpszClass, TRUE);
    if (msg == WM_NCCREATE || msg == WM_CREATE) show_name("static", w, msg, ((CREATESTRUCTW *)lp)->lpszName, TRUE);
    return CallWindowProcW(old_static_w, w, msg, wp, lp);
}

static LRESULT CALLBACK button_w(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE || msg == WM_CREATE) show_name("button", w, msg, ((CREATESTRUCTW *)lp)->lpszName, TRUE);
    return CallWindowProcW(old_button_w, w, msg, wp, lp);
}

static INT_PTR CALLBACK dlg_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    (void)w; (void)wp; (void)lp;
    return msg == WM_INITDIALOG;
}

/* A dialog of a class of the program's own: what its own CREATESTRUCT
 * names. */
static LRESULT CALLBACK own_dialog_a(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE) {
        show_class("the dialog itself", w, ((CREATESTRUCTA *)lp)->lpszClass, FALSE);
        show_name("the dialog itself", w, msg, ((CREATESTRUCTA *)lp)->lpszName, FALSE);
    }
    return DefDlgProcA(w, msg, wp, lp);
}

static LRESULT CALLBACK own_dialog_w(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_NCCREATE) {
        show_class("the dialog itself", w, ((CREATESTRUCTW *)lp)->lpszClass, TRUE);
        show_name("the dialog itself", w, msg, ((CREATESTRUCTW *)lp)->lpszName, TRUE);
    }
    return DefDlgProcW(w, msg, wp, lp);
}

static void own_dialogs(void)
{
    static WORD buf[256];
    DLGTEMPLATE *dlg = (DLGTEMPLATE *)buf;
    const WCHAR *class_name = L"gui2261b_dialog", *title = L"Title";
    WNDCLASSA a;
    WNDCLASSW w;
    WORD *p;
    HWND made;
    int with_title;

    memset(&a, 0, sizeof a);
    a.lpfnWndProc = own_dialog_a;
    a.cbWndExtra = DLGWINDOWEXTRA;
    a.hInstance = GetModuleHandleA(NULL);
    a.lpszClassName = "gui2261b_dialog";
    RegisterClassA(&a);
    memset(&w, 0, sizeof w);
    w.lpfnWndProc = own_dialog_w;
    w.cbWndExtra = DLGWINDOWEXTRA;
    w.hInstance = GetModuleHandleA(NULL);
    w.lpszClassName = L"gui2261b_dialogw";
    RegisterClassW(&w);
    for (with_title = 1; with_title >= 0; with_title--) {
        const WCHAR *t;
        memset(buf, 0, sizeof buf);
        dlg->style = WS_POPUP | WS_CAPTION;
        dlg->cx = 100;
        dlg->cy = 100;
        p = (WORD *)(dlg + 1);
        *p++ = 0;
        for (t = class_name; *t; t++) *p++ = *t;
        *p++ = 0;
        if (with_title) for (t = title; *t; t++) *p++ = *t;
        *p++ = 0;
        dlg_what = with_title ? "A dialog of an A class, titled" : "A dialog of an A class, no title";
        made = CreateDialogIndirectParamA(NULL, dlg, NULL, dlg_proc, 0);
        if (made) DestroyWindow(made);
        dlg_what = with_title ? "W dialog of an A class, titled" : "W dialog of an A class, no title";
        made = CreateDialogIndirectParamW(NULL, dlg, NULL, dlg_proc, 0);
        if (made) DestroyWindow(made);
        /* The same template for the W class: its name one character longer. */
        p = (WORD *)(dlg + 1) + 1;
        for (t = L"gui2261b_dialogw"; *t; t++) *p++ = *t;
        *p++ = 0;
        if (with_title) for (t = title; *t; t++) *p++ = *t;
        *p++ = 0;
        dlg_what = with_title ? "W dialog of a W class, titled" : "W dialog of a W class, no title";
        made = CreateDialogIndirectParamW(NULL, dlg, NULL, dlg_proc, 0);
        if (made) DestroyWindow(made);
    }
}

static WORD *put_item(WORD *p, DWORD style, WORD id, WORD class_atom, const WCHAR *text, WORD ordinal)
{
    DLGITEMTEMPLATE *item;
    p = (WORD *)(((ULONG_PTR)p + 3) & ~(ULONG_PTR)3);
    item = (DLGITEMTEMPLATE *)p;
    item->style = style | WS_CHILD | WS_VISIBLE;
    item->dwExtendedStyle = 0;
    item->x = 4;
    item->y = (short)(4 + 14 * (id - 100));
    item->cx = 60;
    item->cy = 12;
    item->id = id;
    p = (WORD *)(item + 1);
    *p++ = 0xffff;
    *p++ = class_atom;
    if (text) {
        while (*text) *p++ = *text++;
        *p++ = 0;
    } else {
        *p++ = 0xffff;
        *p++ = ordinal;
    }
    *p++ = 0;
    return p;
}

static void dlgname(void)
{
    static WORD buf[512];
    DLGTEMPLATE *dlg = (DLGTEMPLATE *)buf;
    WORD *p;
    HWND probe_static, probe_button, made, control;
    char text[32];
    int id;

    memset(buf, 0, sizeof buf);
    dlg->style = WS_POPUP | WS_CAPTION;
    dlg->cdit = 6;
    dlg->cx = 100;
    dlg->cy = 100;
    p = (WORD *)(dlg + 1);
    *p++ = 0;
    *p++ = 0;
    *p++ = 0;
    p = put_item(p, SS_ICON, 100, 0x0082, NULL, 0x1234);
    p = put_item(p, SS_LEFT, 101, 0x0082, NULL, 0x0041);
    p = put_item(p, SS_LEFT, 102, 0x0082, L"Hello", 0);
    p = put_item(p, SS_LEFT, 103, 0x0082, L"", 0);
    p = put_item(p, BS_PUSHBUTTON, 104, 0x0080, NULL, 0x0042);
    p = put_item(p, SS_BITMAP, 105, 0x0082, NULL, 0x0007);

    probe_static = CreateWindowExA(0, "static", "", 0, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    probe_button = CreateWindowExA(0, "button", "", 0, 0, 0, 10, 10, NULL, NULL, NULL, NULL);

    old_static_a = (WNDPROC)SetClassLongPtrA(probe_static, GCLP_WNDPROC, (LONG_PTR)static_a);
    old_button_a = (WNDPROC)SetClassLongPtrA(probe_button, GCLP_WNDPROC, (LONG_PTR)button_a);
    dlg_what = "A dialog, A class procedure";
    made = CreateDialogIndirectParamA(NULL, dlg, NULL, dlg_proc, 0);
    printf("dlgname %s: made=%d\n", dlg_what, made != NULL);
    for (id = 100; made && id <= 105; id++) {
        control = GetDlgItem(made, id);
        memset(text, 0, sizeof text);
        printf("dlgname %s id %d: there=%d text length=%d", dlg_what, id, control != NULL, GetWindowTextA(control, text, sizeof text));
        printf(" bytes %02x %02x %02x %02x style=%#lx\n", (BYTE)text[0], (BYTE)text[1], (BYTE)text[2], (BYTE)text[3], (DWORD)GetWindowLongA(control, GWL_STYLE) & 0xffff);
    }
    if (made) DestroyWindow(made);
    dlg_what = "W dialog, A class procedure";
    made = CreateDialogIndirectParamW(NULL, dlg, NULL, dlg_proc, 0);
    if (made) DestroyWindow(made);
    dlg_what = "CreateWindowExA";
    made = CreateWindowExA(0, "static", "#4660", SS_ICON | WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    if (made) DestroyWindow(made);
    made = CreateWindowExA(0, "static", NULL, SS_LEFT | WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    if (made) DestroyWindow(made);
    made = CreateWindowExA(0, "static", "\xff\x34\x12", SS_ICON | WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    if (made) DestroyWindow(made);
    SetClassLongPtrA(probe_static, GCLP_WNDPROC, (LONG_PTR)old_static_a);
    SetClassLongPtrA(probe_button, GCLP_WNDPROC, (LONG_PTR)old_button_a);

    old_static_w = (WNDPROC)SetClassLongPtrW(probe_static, GCLP_WNDPROC, (LONG_PTR)static_w);
    old_button_w = (WNDPROC)SetClassLongPtrW(probe_button, GCLP_WNDPROC, (LONG_PTR)button_w);
    dlg_what = "W dialog, W class procedure";
    made = CreateDialogIndirectParamW(NULL, dlg, NULL, dlg_proc, 0);
    if (made) DestroyWindow(made);
    dlg_what = "A dialog, W class procedure";
    made = CreateDialogIndirectParamA(NULL, dlg, NULL, dlg_proc, 0);
    if (made) DestroyWindow(made);
    dlg_what = "CreateWindowExW";
    made = CreateWindowExW(0, L"static", L"#4660", SS_ICON | WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    if (made) DestroyWindow(made);
    made = CreateWindowExW(0, L"static", L"\xffff\x1234", SS_ICON | WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    if (made) DestroyWindow(made);
    SetClassLongPtrW(probe_static, GCLP_WNDPROC, (LONG_PTR)old_static_w);
    SetClassLongPtrW(probe_button, GCLP_WNDPROC, (LONG_PTR)old_button_w);
    DestroyWindow(probe_static);
    DestroyWindow(probe_button);
    own_dialogs();
}

/* ---- lookup: functions programs find with GetProcAddress ---- */

typedef struct { int deviceType; int originId; } SOURCE;
typedef BOOL (WINAPI *InputSource)(SOURCE *);
static InputSource input_source;
static int seen_messages;

static void show_source(const char *what)
{
    SOURCE s;
    BOOL ok;
    DWORD err;
    s.deviceType = s.originId = (int)MARK;
    SetLastError(MARK);
    ok = input_source(&s);
    err = GetLastError();
    printf("lookup GetCurrentInputMessageSource %s: ok=%d err=%lu", what, ok, err == MARK ? 0 : err);
    if (s.deviceType == (int)MARK) printf(" untouched\n");
    else printf(" deviceType=%d originId=%d\n", s.deviceType, s.originId);
}

static LRESULT CALLBACK source_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_USER + 1) show_source(wp ? "in a posted message" : "in a sent message");
    if (msg == WM_KEYDOWN && wp == VK_F13 && !(seen_messages & 1)) {
        seen_messages |= 1;
        show_source("in WM_KEYDOWN from SendInput");
    }
    if (msg == WM_MOUSEMOVE && !(seen_messages & 2)) {
        seen_messages |= 2;
        show_source("in WM_MOUSEMOVE");
    }
    if (msg == WM_TIMER && !(seen_messages & 4)) {
        seen_messages |= 4;
        show_source("in WM_TIMER");
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static HWND plain_window(WNDPROC proc, const char *class_name, int width)
{
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = class_name;
    RegisterClassA(&wc);
    return CreateWindowExA(0, class_name, "gui2261b", WS_POPUP | WS_VISIBLE, 0, 0, width, 100, NULL, NULL, wc.hInstance, NULL);
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    MSG m;
    while (GetTickCount() < end) {
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
        Sleep(10);
    }
}

static void lookup_input(void)
{
    typedef HKL (WINAPI *LoadEx)(HKL, LPCWSTR, UINT);
    LoadEx load_ex = (LoadEx)GetProcAddress(user32, "LoadKeyboardLayoutEx");
    MOUSEMOVEPOINT in, out[64];
    HWND w;
    INPUT keys[2];
    int ret;
    DWORD err;
    HKL now = GetKeyboardLayout(0), got;
    WCHAR own_name[KL_NAMELENGTH];

    input_source = (InputSource)GetProcAddress(user32, "GetCurrentInputMessageSource");
    printf("lookup exported: GetCurrentInputMessageSource=%d LoadKeyboardLayoutEx=%d GetMouseMovePointsEx=%d\n", input_source != NULL, load_ex != NULL,
           GetProcAddress(user32, "GetMouseMovePointsEx") != NULL);
    if (input_source) {
        BOOL ok;
        show_source("outside a message");
        SetLastError(MARK);
        ok = input_source(NULL);
        printf("lookup GetCurrentInputMessageSource NULL: ok=%d err=%lu\n", ok, GetLastError() == MARK ? 0 : GetLastError());
        w = plain_window(source_proc, "gui2261b_source", 200);
        SendMessageA(w, WM_USER + 1, 0, 0);
        PostMessageA(w, WM_USER + 1, 1, 0);
        SetTimer(w, 1, 20, NULL);
        SetForegroundWindow(w);
        SetFocus(w);
        memset(keys, 0, sizeof keys);
        keys[0].type = keys[1].type = INPUT_KEYBOARD;
        keys[0].ki.wVk = keys[1].ki.wVk = VK_F13;
        keys[1].ki.dwFlags = KEYEVENTF_KEYUP;
        printf("lookup SendInput keys: %u\n", SendInput(2, keys, sizeof(INPUT)));
        SetCursorPos(50, 50);
        SetCursorPos(60, 60);
        pump(300);
        printf("lookup messages seen: key=%d mouse=%d timer=%d\n", seen_messages & 1, (seen_messages & 2) != 0, (seen_messages & 4) != 0);
        show_source("after the messages");
        DestroyWindow(w);
    }

#define POINTS(what, size, pin, pout, count, resolution) \
    SetLastError(MARK); \
    ret = GetMouseMovePointsEx(size, pin, pout, count, resolution); \
    err = GetLastError(); \
    printf("lookup GetMouseMovePointsEx %s: ret=%d err=%lu\n", what, ret, err == MARK ? 0 : err);
    memset(&in, 0, sizeof in);
    in.x = 12345;
    in.y = 23456;
    POINTS("a point never seen", sizeof in, &in, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("size 0", 0, &in, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("size one less", sizeof in - 1, &in, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("size one more", sizeof in + 1, &in, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("NULL in", sizeof in, NULL, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("NULL out", sizeof in, &in, NULL, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("NULL out, count 0", sizeof in, &in, NULL, 0, GMMP_USE_DISPLAY_POINTS)
    POINTS("count 0", sizeof in, &in, out, 0, GMMP_USE_DISPLAY_POINTS)
    POINTS("count -1", sizeof in, &in, out, -1, GMMP_USE_DISPLAY_POINTS)
    POINTS("count 65", sizeof in, &in, out, 65, GMMP_USE_DISPLAY_POINTS)
    POINTS("count 1", sizeof in, &in, out, 1, GMMP_USE_DISPLAY_POINTS)
    POINTS("resolution 0", sizeof in, &in, out, 64, 0)
    POINTS("resolution 2", sizeof in, &in, out, 64, GMMP_USE_HIGH_RESOLUTION_POINTS)
    POINTS("resolution 3", sizeof in, &in, out, 64, 3)
    POINTS("size and resolution wrong", 0, &in, out, 64, 3)
    POINTS("size wrong and NULL in", 0, NULL, out, 64, GMMP_USE_DISPLAY_POINTS)
    POINTS("count -1 and NULL in", sizeof in, NULL, out, -1, GMMP_USE_DISPLAY_POINTS)
    POINTS("resolution 3 and NULL in", sizeof in, NULL, out, 64, 3)
    POINTS("resolution 3 and count 65", sizeof in, &in, out, 65, 3)
    {
        POINT at;
        SetCursorPos(70, 70);
        SetCursorPos(80, 80);
        pump(50);
        GetCursorPos(&at);
        memset(&in, 0, sizeof in);
        in.x = at.x;
        in.y = at.y;
        SetLastError(MARK);
        ret = GetMouseMovePointsEx(sizeof in, &in, out, 64, GMMP_USE_DISPLAY_POINTS);
        err = GetLastError();
        printf("lookup GetMouseMovePointsEx the cursor's place after SetCursorPos: found=%d err=%lu\n", ret > 0, ret > 0 || err == MARK ? 0 : err);
    }

    if (load_ex) {
        GetKeyboardLayoutNameW(own_name);
#define LOAD(what, hkl, name, flags) \
        SetLastError(MARK); \
        got = NULL; \
        __try { got = load_ex(hkl, name, flags); err = GetLastError(); } \
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); got = (HKL)(ULONG_PTR)1; } \
        printf("lookup LoadKeyboardLayoutEx %s: %s err=%#lx\n", what, got == (HKL)(ULONG_PTR)1 ? "raised" : !got ? "NULL" : got == now ? "the current layout" : "another layout", \
               err == MARK ? 0 : err);
        LOAD("NULL layout, the current one's name", NULL, own_name, 0)
        LOAD("the current layout, its name", now, own_name, 0)
        LOAD("NULL layout, 00000409", NULL, L"00000409", 0)
        LOAD("the current layout, 00000409", now, L"00000409", 0)
        LOAD("NULL layout, 00000409, KLF_ACTIVATE", NULL, L"00000409", KLF_ACTIVATE)
        LOAD("NULL layout, 00000409, KLF_NOTELLSHELL", NULL, L"00000409", KLF_NOTELLSHELL)
        LOAD("NULL layout, empty name", NULL, L"", 0)
        LOAD("NULL layout, no name", NULL, NULL, 0)
        LOAD("NULL layout, a name that is no number", NULL, L"gui2261b", 0)
        LOAD("NULL layout, 0000ffff", NULL, L"0000ffff", 0)
        LOAD("a value that is no layout, 00000409", (HKL)(ULONG_PTR)0x12345678, L"00000409", 0)
        LOAD("a value that is no layout, 0000ffff", (HKL)(ULONG_PTR)0x12345678, L"0000ffff", 0)
        LOAD("NULL layout, 00000409, flags 0x80000000", NULL, L"00000409", 0x80000000)
        LOAD("the current layout, a name that is no number", now, L"gui2261b", 0)
        LOAD("the current layout, 0000ffff", now, L"0000ffff", 0)
        LOAD("the current layout, empty name", now, L"", 0)
        LOAD("the current layout, 00000407", now, L"00000407", 0)
        LOAD("the current layout, 00000407, KLF_ACTIVATE", now, L"00000407", KLF_ACTIVATE)
        printf("lookup LoadKeyboardLayoutEx afterwards: the thread's layout is %s\n", GetKeyboardLayout(0) == now ? "the same" : "another");
        {
            HKL list[16];
            int n = GetKeyboardLayoutList(16, list), i, same = 0;
            for (i = 0; i < n; i++) same += list[i] == now;
            printf("lookup LoadKeyboardLayoutEx afterwards: %d layouts loaded, the first one among them=%d\n", n, same);
        }
        SetLastError(MARK);
        got = LoadKeyboardLayoutW(L"0000ffff", 0);
        printf("lookup LoadKeyboardLayoutW 0000ffff: %s err=%lu\n", !got ? "NULL" : got == now ? "the current layout" : "another layout", GetLastError() == MARK ? 0 : GetLastError());
        SetLastError(MARK);
        got = LoadKeyboardLayoutW(L"gui2261b", 0);
        printf("lookup LoadKeyboardLayoutW a name that is no number: %s err=%lu\n", !got ? "NULL" : got == now ? "the current layout" : "another layout",
               GetLastError() == MARK ? 0 : GetLastError());
    }
}

/* The undocumented ones are called by their arguments as programs call
 * them; in a 64-bit program a wrong count cannot unbalance the stack. */
#ifdef _WIN64
static void shape(const char *what, HRGN r)
{
    RECT box;
    int kind = GetRgnBox(r, &box);
    printf("lookup MirrorRgn %s: kind=%d box=%ld,%ld,%ld,%ld\n", what, kind, box.left, box.top, box.right, box.bottom);
}

static void lookup_internal(void)
{
    typedef BOOL (WINAPI *Mirror)(HWND, HRGN);
    typedef HICON (WINAPI *WindowIcon)(HWND, UINT);
    typedef BOOL (WINAPI *Policy)(DWORD, DWORD);
    Mirror mirror = (Mirror)GetProcAddress(gdi32, "MirrorRgn");
    WindowIcon window_icon = (WindowIcon)GetProcAddress(user32, "InternalGetWindowIcon");
    Policy policy = (Policy)GetProcAddress(user32, "SetProcessLaunchForegroundPolicy");
    HWND w = plain_window(DefWindowProcA, "gui2261b_plain", 200), child;
    HRGN r, r2;
    BOOL ok;
    RECT client;
    DWORD err;

    printf("lookup exported: MirrorRgn=%d InternalGetWindowIcon=%d SetProcessLaunchForegroundPolicy=%d\n", mirror != NULL, window_icon != NULL, policy != NULL);
    GetClientRect(w, &client);
    printf("lookup MirrorRgn window client: %ld x %ld\n", client.right, client.bottom);
    if (mirror) {
#define MIRROR(what, wnd, rgn) \
        SetLastError(MARK); \
        ok = FALSE; \
        __try { ok = mirror(wnd, rgn); err = GetLastError(); } \
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); ok = -1; } \
        printf("lookup MirrorRgn %s: ok=%d err=%#lx\n", what, ok, err == MARK ? 0 : err);
        r = CreateRectRgn(10, 10, 50, 40);
        MIRROR("a rectangle in a 200 wide window", w, r)
        shape("a rectangle in a 200 wide window, after", r);
        MIRROR("the same again", w, r)
        shape("the same again, after", r);
        DeleteObject(r);
        r = CreateRectRgn(-30, 0, 260, 20);
        MIRROR("a rectangle wider than the window", w, r)
        shape("a rectangle wider than the window, after", r);
        DeleteObject(r);
        r = CreateRectRgn(0, 0, 10, 10);
        r2 = CreateRectRgn(100, 50, 130, 60);
        CombineRgn(r, r, r2, RGN_OR);
        MIRROR("two rectangles", w, r)
        shape("two rectangles, after", r);
        printf("lookup MirrorRgn two rectangles, after: has 199,0=%d has 190,5=%d has 70,55=%d has 99,55=%d has 100,55=%d has 69,55=%d\n", PtInRegion(r, 199, 0),
               PtInRegion(r, 190, 5), PtInRegion(r, 70, 55), PtInRegion(r, 99, 55), PtInRegion(r, 100, 55), PtInRegion(r, 69, 55));
        DeleteObject(r2);
        DeleteObject(r);
        r = CreateRectRgn(0, 0, 0, 0);
        MIRROR("an empty region", w, r)
        shape("an empty region, after", r);
        DeleteObject(r);
        r = CreateRectRgn(10, 10, 50, 40);
        MIRROR("no window", NULL, r)
        shape("no window, after", r);
        MIRROR("a value that is no window", (HWND)(ULONG_PTR)0x12345, r)
        shape("a value that is no window, after", r);
        MIRROR("no region", w, NULL)
        MIRROR("a value that is no region", w, (HRGN)(ULONG_PTR)0x12345)
        MIRROR("a brush for the region", w, (HRGN)GetStockObject(WHITE_BRUSH))
        child = CreateWindowExA(0, "static", "", WS_CHILD, 20, 20, 60, 30, w, NULL, NULL, NULL);
        MIRROR("a 60 wide child", child, r)
        shape("a 60 wide child, after", r);
        DeleteObject(r);
        r = CreateRectRgn(10, 10, 50, 40);
        SetWindowLongA(w, GWL_EXSTYLE, GetWindowLongA(w, GWL_EXSTYLE) | WS_EX_LAYOUTRTL);
        MIRROR("a window with WS_EX_LAYOUTRTL", w, r)
        shape("a window with WS_EX_LAYOUTRTL, after", r);
        DeleteObject(r);
        SetWindowLongA(w, GWL_EXSTYLE, GetWindowLongA(w, GWL_EXSTYLE) & ~WS_EX_LAYOUTRTL);
    }
    if (window_icon) {
        HICON big = LoadIconA(NULL, IDI_QUESTION), small_icon = LoadIconA(NULL, IDI_WARNING), class_icon = LoadIconA(NULL, IDI_ERROR), got;
        UINT type;
#define ICON(what) \
        for (type = 0; type < 4; type++) { \
            SetLastError(MARK); \
            got = NULL; \
            __try { got = window_icon(w, type); err = GetLastError(); } \
            __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); got = (HICON)(ULONG_PTR)1; } \
            printf("lookup InternalGetWindowIcon %s, type %u: %s err=%#lx\n", what, type, \
                   got == (HICON)(ULONG_PTR)1 ? "raised" : !got ? "NULL" : got == big ? "the big icon set" : got == small_icon ? "the small icon set" : got == class_icon ? "the class icon" : \
                   got == LoadIconA(NULL, IDI_APPLICATION) ? "IDI_APPLICATION" : "another icon", err == MARK ? 0 : err); \
        }
        ICON("a window with no icon")
        SetClassLongPtrA(w, GCLP_HICON, (LONG_PTR)class_icon);
        ICON("a window with a class icon")
        SendMessageA(w, WM_SETICON, ICON_BIG, (LPARAM)big);
        ICON("a window with a big icon set")
        SendMessageA(w, WM_SETICON, ICON_SMALL, (LPARAM)small_icon);
        ICON("a window with both icons set")
        SetLastError(MARK);
        got = window_icon(NULL, ICON_BIG);
        printf("lookup InternalGetWindowIcon no window: %s err=%lu\n", got ? "an icon" : "NULL", GetLastError() == MARK ? 0 : GetLastError());
        SetLastError(MARK);
        got = window_icon((HWND)(ULONG_PTR)0x12345, ICON_BIG);
        printf("lookup InternalGetWindowIcon a value that is no window: %s err=%lu\n", got ? "an icon" : "NULL", GetLastError() == MARK ? 0 : GetLastError());
    }
    if (policy) {
#define POLICY(what, pid, flags) \
        SetLastError(MARK); \
        ok = policy(pid, flags); \
        err = GetLastError(); \
        printf("lookup SetProcessLaunchForegroundPolicy %s: ok=%d err=%lu\n", what, ok, err == MARK ? 0 : err);
        POLICY("own process, 0", GetCurrentProcessId(), 0)
        POLICY("own process, 1", GetCurrentProcessId(), 1)
        POLICY("own process, 2", GetCurrentProcessId(), 2)
        POLICY("own process, 3", GetCurrentProcessId(), 3)
        POLICY("own process, 0x100", GetCurrentProcessId(), 0x100)
        POLICY("process 0, 0", 0, 0)
        POLICY("process 0, 1", 0, 1)
        POLICY("a process there is not, 0", 0x7ffffff0, 0)
        POLICY("a process there is not, 1", 0x7ffffff0, 1)
    }
    DestroyWindow(w);
}

static void dpi_get(const char *what, HANDLE process)
{
    typedef BOOL (WINAPI *GetAwareness)(HANDLE, DWORD *);
    GetAwareness get = (GetAwareness)GetProcAddress(user32, "GetProcessDpiAwarenessInternal");
    DWORD value = MARK, err;
    BOOL ok = -1;
    if (!get) return;
    SetLastError(MARK);
    __try { ok = get(process, &value); err = GetLastError(); }
    __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
    printf("lookup GetProcessDpiAwarenessInternal %s: ok=%d", what, ok);
    if (value == MARK) printf(" untouched");
    else printf(" value=%lu", value);
    printf(" err=%#lx\n", err == MARK ? 0 : err);
}

static void lookup_dpi(const char *which)
{
    typedef BOOL (WINAPI *GetAwareness)(HANDLE, DWORD *);
    typedef BOOL (WINAPI *SetAwareness)(DWORD);
    typedef BOOL (WINAPI *MonitorDpi)(HMONITOR, UINT, UINT *, UINT *);
    typedef BOOL (WINAPI *PointFn)(HWND, POINT *);
    GetAwareness get = (GetAwareness)GetProcAddress(user32, "GetProcessDpiAwarenessInternal");
    SetAwareness set = (SetAwareness)GetProcAddress(user32, "SetProcessDpiAwarenessInternal");
    MonitorDpi monitor_dpi = (MonitorDpi)GetProcAddress(user32, "GetDpiForMonitorInternal");
    PointFn to_physical = (PointFn)GetProcAddress(user32, "LogicalToPhysicalPointForPerMonitorDPI");
    PointFn to_logical = (PointFn)GetProcAddress(user32, "PhysicalToLogicalPointForPerMonitorDPI");
    int first = -100, second = -100;
    BOOL ok;
    DWORD err;

    if (sscanf(which, "dpiset:%d:%d", &first, &second) >= 1) {
        char what[64];
        dpi_get("at start", GetCurrentProcess());
        if (!set) return;
        SetLastError(MARK);
        ok = set((DWORD)first);
        err = GetLastError();
        printf("lookup SetProcessDpiAwarenessInternal first %d: ok=%d err=%lu\n", first, ok, err == MARK ? 0 : err);
        sprintf(what, "after the first %d", first);
        dpi_get(what, GetCurrentProcess());
        if (second != -100) {
            SetLastError(MARK);
            ok = set((DWORD)second);
            err = GetLastError();
            printf("lookup SetProcessDpiAwarenessInternal %d after %d: ok=%d err=%lu\n", second, first, ok, err == MARK ? 0 : err);
            sprintf(what, "after %d then %d", first, second);
            dpi_get(what, GetCurrentProcess());
        }
        return;
    }
    printf("lookup exported: GetProcessDpiAwarenessInternal=%d SetProcessDpiAwarenessInternal=%d GetDpiForMonitorInternal=%d LogicalToPhysicalPointForPerMonitorDPI=%d PhysicalToLogicalPointForPerMonitorDPI=%d\n",
           get != NULL, set != NULL, monitor_dpi != NULL, to_physical != NULL, to_logical != NULL);
    dpi_get("the current process's handle", GetCurrentProcess());
    dpi_get("NULL", NULL);
    dpi_get("a value that is no handle", (HANDLE)(ULONG_PTR)0x7ffc);
    {
        HANDLE event = CreateEventA(NULL, FALSE, FALSE, NULL), self = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
        HANDLE weak = OpenProcess(SYNCHRONIZE, FALSE, GetCurrentProcessId());
        dpi_get("an event's handle", event);
        dpi_get("a handle to itself with PROCESS_QUERY_LIMITED_INFORMATION", self);
        dpi_get("a handle to itself with SYNCHRONIZE alone", weak);
        CloseHandle(event);
        CloseHandle(self);
        CloseHandle(weak);
    }
    if (get) {
        ok = -1;
        SetLastError(MARK);
        __try { ok = get(GetCurrentProcess(), NULL); err = GetLastError(); }
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
        printf("lookup GetProcessDpiAwarenessInternal no place for the value: ok=%d err=%#lx\n", ok, err == MARK ? 0 : err);
    }
    if (monitor_dpi) {
        POINT origin = { 0, 0 };
        HMONITOR m = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
        UINT type, x, y;
        for (type = 0; type < 5; type++) {
            x = y = MARK;
            SetLastError(MARK);
            ok = monitor_dpi(m, type, &x, &y);
            err = GetLastError();
            printf("lookup GetDpiForMonitorInternal the primary monitor, type %u: ok=%d x=%d y=%d err=%lu\n", type, ok, (int)x, (int)y, err == MARK ? 0 : err);
        }
        x = y = MARK;
        SetLastError(MARK);
        ok = monitor_dpi(NULL, 0, &x, &y);
        err = GetLastError();
        printf("lookup GetDpiForMonitorInternal no monitor: ok=%d x=%d y=%d err=%lu\n", ok, (int)x, (int)y, err == MARK ? 0 : err);
        x = y = MARK;
        SetLastError(MARK);
        ok = monitor_dpi((HMONITOR)(ULONG_PTR)0x12345, 0, &x, &y);
        err = GetLastError();
        printf("lookup GetDpiForMonitorInternal a value that is no monitor: ok=%d x=%d y=%d err=%lu\n", ok, (int)x, (int)y, err == MARK ? 0 : err);
        x = y = MARK;
        SetLastError(MARK);
        ok = monitor_dpi(NULL, 3, &x, &y);
        err = GetLastError();
        printf("lookup GetDpiForMonitorInternal no monitor, type 3: ok=%d err=%lu\n", ok, err == MARK ? 0 : err);
        SetLastError(MARK);
        ok = monitor_dpi(NULL, 2, &x, &y);
        err = GetLastError();
        printf("lookup GetDpiForMonitorInternal no monitor, type 2: ok=%d err=%lu\n", ok, err == MARK ? 0 : err);
        ok = -1;
        SetLastError(MARK);
        __try { ok = monitor_dpi(m, 3, NULL, &y); err = GetLastError(); }
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
        printf("lookup GetDpiForMonitorInternal no place for x, type 3: ok=%d err=%#lx\n", ok, err == MARK ? 0 : err);
        ok = -1;
        SetLastError(MARK);
        __try { ok = monitor_dpi(NULL, 0, NULL, &y); err = GetLastError(); }
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
        printf("lookup GetDpiForMonitorInternal no place for x, no monitor: ok=%d err=%#lx\n", ok, err == MARK ? 0 : err);
        ok = -1;
        SetLastError(MARK);
        __try { ok = monitor_dpi(m, 0, NULL, &y); err = GetLastError(); }
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
        printf("lookup GetDpiForMonitorInternal no place for x: ok=%d err=%#lx\n", ok, err == MARK ? 0 : err);
        ok = -1;
        SetLastError(MARK);
        __try { ok = monitor_dpi(m, 0, &x, NULL); err = GetLastError(); }
        __except (EXCEPTION_EXECUTE_HANDLER) { err = GetExceptionCode(); }
        printf("lookup GetDpiForMonitorInternal no place for y: ok=%d err=%#lx\n", ok, err == MARK ? 0 : err);
    }
    {
        HWND w = plain_window(DefWindowProcA, "gui2261b_dpi", 200);
        POINT pt;
        int i;
        PointFn fns[2];
        const char *names[2] = { "LogicalToPhysicalPointForPerMonitorDPI", "PhysicalToLogicalPointForPerMonitorDPI" };
        fns[0] = to_physical;
        fns[1] = to_logical;
        for (i = 0; i < 2; i++) {
            if (!fns[i]) continue;
            pt.x = 30;
            pt.y = 40;
            SetLastError(MARK);
            ok = fns[i](w, &pt);
            err = GetLastError();
            printf("lookup %s a window: ok=%d point=%ld,%ld err=%lu\n", names[i], ok, pt.x, pt.y, err == MARK ? 0 : err);
            pt.x = 30;
            pt.y = 40;
            SetLastError(MARK);
            ok = fns[i](NULL, &pt);
            err = GetLastError();
            printf("lookup %s no window: ok=%d point=%ld,%ld err=%lu\n", names[i], ok, pt.x, pt.y, err == MARK ? 0 : err);
            pt.x = 30;
            pt.y = 40;
            SetLastError(MARK);
            ok = fns[i]((HWND)(ULONG_PTR)0x12345, &pt);
            err = GetLastError();
            printf("lookup %s a value that is no window: ok=%d point=%ld,%ld err=%lu\n", names[i], ok, pt.x, pt.y, err == MARK ? 0 : err);
            pt.x = -5000;
            pt.y = 90000;
            SetLastError(MARK);
            ok = fns[i](w, &pt);
            err = GetLastError();
            printf("lookup %s a window, a point off the screen: ok=%d point=%ld,%ld err=%lu\n", names[i], ok, pt.x, pt.y, err == MARK ? 0 : err);
        }
        DestroyWindow(w);
    }
}
#endif

/* ---- devprop: SetupDiGetDevicePropertyW ---- */

typedef struct { GUID fmtid; ULONG pid; } PROPKEY;
typedef BOOL (WINAPI *GetProperty)(HDEVINFO, SP_DEVINFO_DATA *, const PROPKEY *, ULONG *, BYTE *, DWORD, DWORD *, DWORD);

static const GUID group_device = { 0xa45c254e, 0xdf1c, 0x4efd, { 0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0 } };
static const GUID group_name = { 0xb725f130, 0x47ef, 0x101a, { 0xa5, 0xf1, 0x02, 0x60, 0x8c, 0x9e, 0xeb, 0xac } };
static const GUID group_instance = { 0x78c34fc8, 0x104a, 0x4aca, { 0x9e, 0xa4, 0x52, 0x4d, 0x52, 0x99, 0x6e, 0x57 } };
static const GUID group_relations = { 0x4340a6c5, 0x93fa, 0x4706, { 0x97, 0x2c, 0x7b, 0x64, 0x80, 0x08, 0xa5, 0xa7 } };
static const GUID group_driver = { 0xa8b865dd, 0x2e3d, 0x4094, { 0xad, 0x97, 0xe5, 0x93, 0xa7, 0x0c, 0x75, 0xd6 } };
static const GUID group_none = { 0x12345678, 0x1234, 0x1234, { 1, 2, 3, 4, 5, 6, 7, 8 } };

static void prop_case(GetProperty get, const char *what, HDEVINFO set, SP_DEVINFO_DATA *dev, const GUID *group, ULONG pid, BOOL with_type, int room, BOOL with_needed,
                      DWORD flags)
{
    static BYTE buf[2048];
    PROPKEY key;
    ULONG type = MARK;
    DWORD needed = MARK, err, i, shown;
    BOOL ok;
    key.fmtid = *group;
    key.pid = pid;
    memset(buf, 0xee, sizeof buf);
    SetLastError(MARK);
    ok = get(set, dev, group ? &key : NULL, with_type ? &type : NULL, room < 0 ? NULL : buf, room < 0 ? 0 : (DWORD)room, with_needed ? &needed : NULL, flags);
    err = GetLastError();
    printf("devprop %s: ok=%d err=%#lx", what, ok, err == MARK ? 0xdeadbeef : err);
    if (with_type) {
        if (type == MARK) printf(" type untouched");
        else printf(" type=%#lx", type);
    }
    if (with_needed) {
        if (needed == MARK) printf(" needed untouched");
        else printf(" needed=%lu", needed);
    }
    if (ok && room > 0 && needed != MARK) {
        shown = needed < 96 ? needed : 96;
        printf(" data");
        for (i = 0; i < shown; i++) printf(" %02x", buf[i]);
    } else if (room > 0) {
        printf(" buffer %s", buf[0] == 0xee && buf[1] == 0xee ? "untouched" : "written");
    }
    printf("\n");
}

static void prop_device(GetProperty get, const char *name, HDEVINFO set, SP_DEVINFO_DATA *dev)
{
    static const struct { const char *name; const GUID *group; ULONG pid; } keys[] = {
        { "DeviceDesc", &group_device, 2 },   { "HardwareIds", &group_device, 3 }, { "CompatibleIds", &group_device, 4 }, { "Service", &group_device, 6 },
        { "Class", &group_device, 9 },        { "ClassGuid", &group_device, 10 },  { "Driver", &group_device, 11 },       { "ConfigFlags", &group_device, 12 },
        { "Manufacturer", &group_device, 13 }, { "FriendlyName", &group_device, 14 }, { "LocationInfo", &group_device, 15 }, { "PDOName", &group_device, 16 },
        { "Capabilities", &group_device, 17 }, { "UINumber", &group_device, 18 },  { "EnumeratorName", &group_device, 24 }, { "Address", &group_device, 30 },
        { "NAME", &group_name, 10 },          { "InstanceId", &group_instance, 256 }, { "Parent", &group_relations, 8 },  { "Children", &group_relations, 9 },
        { "DriverVersion", &group_driver, 3 }, { "DriverDesc", &group_driver, 4 },  { "DriverProvider", &group_driver, 9 }, { "a key there is not", &group_none, 2 },
        { "pid 0 of the device group", &group_device, 0 }, { "pid 1 of the device group", &group_device, 1 }, { "pid 999 of the device group", &group_device, 999 },
    };
    char what[128];
    int i;
    for (i = 0; i < (int)(sizeof keys / sizeof keys[0]); i++) {
        sprintf(what, "%s %s", name, keys[i].name);
        prop_case(get, what, set, dev, keys[i].group, keys[i].pid, TRUE, 2048, TRUE, 0);
    }
    sprintf(what, "%s DeviceDesc, no buffer", name);
    prop_case(get, what, set, dev, &group_device, 2, TRUE, -1, TRUE, 0);
    sprintf(what, "%s DeviceDesc, no buffer, no needed", name);
    prop_case(get, what, set, dev, &group_device, 2, TRUE, -1, FALSE, 0);
    sprintf(what, "%s DeviceDesc, 2 bytes", name);
    prop_case(get, what, set, dev, &group_device, 2, TRUE, 2, TRUE, 0);
    sprintf(what, "%s DeviceDesc, no type", name);
    prop_case(get, what, set, dev, &group_device, 2, FALSE, 2048, TRUE, 0);
    sprintf(what, "%s DeviceDesc, no needed", name);
    prop_case(get, what, set, dev, &group_device, 2, TRUE, 2048, FALSE, 0);
    sprintf(what, "%s DeviceDesc, flags 1", name);
    prop_case(get, what, set, dev, &group_device, 2, TRUE, 2048, TRUE, 1);
    /* (No key at all: Windows faults, run 51870003411.) */
    sprintf(what, "%s ClassGuid, 4 bytes", name);
    prop_case(get, what, set, dev, &group_device, 10, TRUE, 4, TRUE, 0);
    sprintf(what, "%s a key there is not, no buffer", name);
    prop_case(get, what, set, dev, &group_none, 2, TRUE, -1, TRUE, 0);
}

static void devprop(void)
{
    static const GUID monitor_class = { 0x4d36e96e, 0xe325, 0x11ce, { 0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18 } };
    GetProperty get = (GetProperty)GetProcAddress(GetModuleHandleA("setupapi.dll"), "SetupDiGetDevicePropertyW");
    HDEVINFO set;
    SP_DEVINFO_DATA dev, bad;
    WCHAR id[256];
    BOOL ok;

    printf("devprop exported: %d\n", get != NULL);
    if (!get) return;
    set = SetupDiCreateDeviceInfoList(NULL, NULL);
    memset(&dev, 0, sizeof dev);
    dev.cbSize = sizeof dev;
    ok = SetupDiOpenDeviceInfoW(set, L"ROOT\\BASICDISPLAY\\0000", NULL, 0, &dev);
    printf("devprop ROOT\\BASICDISPLAY\\0000: opened=%d\n", ok);
    if (ok) {
        prop_device(get, "display", set, &dev);
        bad = dev;
        bad.cbSize = sizeof dev - 4;
        prop_case(get, "display, a short SP_DEVINFO_DATA", set, &bad, &group_device, 2, TRUE, 2048, TRUE, 0);
        bad = dev;
        bad.Reserved = 0x1234;
        prop_case(get, "display, a device of no set", set, &bad, &group_device, 2, TRUE, 2048, TRUE, 0);
        prop_case(get, "display, no device", set, NULL, &group_device, 2, TRUE, 2048, TRUE, 0);
        prop_case(get, "no set", NULL, &dev, &group_device, 2, TRUE, 2048, TRUE, 0);
        prop_case(get, "INVALID_HANDLE_VALUE for the set", INVALID_HANDLE_VALUE, &dev, &group_device, 2, TRUE, 2048, TRUE, 0);
    }
    SetupDiDestroyDeviceInfoList(set);
    prop_case(get, "a set destroyed", set, &dev, &group_device, 2, TRUE, 2048, TRUE, 0);

    set = SetupDiGetClassDevsW(&monitor_class, NULL, NULL, 0);
    memset(&dev, 0, sizeof dev);
    dev.cbSize = sizeof dev;
    ok = SetupDiEnumDeviceInfo(set, 0, &dev);
    printf("devprop first monitor: there=%d\n", ok);
    if (ok) {
        id[0] = 0;
        SetupDiGetDeviceInstanceIdW(set, &dev, id, 256, NULL);
        printf("devprop first monitor: id=%ls\n", id);
        prop_device(get, "monitor", set, &dev);
    }
    SetupDiDestroyDeviceInfoList(set);
}

/* ── A popup item whose submenu was destroyed, tracked with keys ────── */

static HMENU dead_top, dead_sub;
static const WPARAM *dead_keys;
static int dead_key_count, dead_idles;

static const char *dead_menu_name(HMENU m)
{
    return m == dead_top ? "top" : m == dead_sub ? "sub" : m == NULL ? "NULL" : "other";
}

static LRESULT CALLBACK dead_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    int i;
    switch (msg) {
    case WM_ENTERIDLE:
        if (wp != MSGF_MENU) break;
        if (++dead_idles > 24) {
            printf("deadsub   24 idles: EndMenu\n");
            EndMenu();
            return 0;
        }
        for (i = 0; i < dead_key_count; i++) PostMessageA(w, WM_KEYDOWN, dead_keys[i], 0);
        return 0;
    case WM_INITMENUPOPUP:
        printf("deadsub   WM_INITMENUPOPUP %s index=%d\n", dead_menu_name((HMENU)wp), (int)LOWORD(lp));
        break;
    case WM_UNINITMENUPOPUP:
        printf("deadsub   WM_UNINITMENUPOPUP %s\n", dead_menu_name((HMENU)wp));
        break;
    case WM_MENUSELECT:
        printf("deadsub   WM_MENUSELECT item=%#x flags=%#x %s\n", (unsigned)LOWORD(wp), (unsigned)HIWORD(wp), dead_menu_name((HMENU)lp));
        break;
    case WM_COMMAND:
        printf("deadsub   WM_COMMAND %#x\n", (unsigned)wp);
        break;
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void dead_show(const char *what)
{
    MENUITEMINFOA info;
    BOOL ok;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.fMask = MIIM_SUBMENU | MIIM_ID | MIIM_FTYPE | MIIM_STATE;
    SetLastError(0);
    ok = GetMenuItemInfoA(dead_top, 0, TRUE, &info);
    printf("deadsub %s: GetMenuItemInfo ok=%d submenu=%s id is the submenu=%d state=%#x err=%lu\n", what, ok, dead_menu_name(info.hSubMenu), info.wID == (UINT)(UINT_PTR)dead_sub, info.fState, GetLastError());
    SetLastError(0);
    printf("deadsub %s: GetMenuItemCount(sub)=%d err=%lu\n", what, GetMenuItemCount(dead_sub), GetLastError());
    printf("deadsub %s: GetSubMenu=%s GetMenuState=%#x GetMenuItemID=%#x IsMenu(sub)=%d\n", what, dead_menu_name(GetSubMenu(dead_top, 0)),
           GetMenuState(dead_top, 0, MF_BYPOSITION), GetMenuItemID(dead_top, 0), IsMenu(dead_sub));
}

static void dead_case(HWND w, const char *what, BOOL destroy, BOOL second_item, const WPARAM *keys, int count)
{
    int ret;
    dead_top = CreatePopupMenu();
    dead_sub = CreatePopupMenu();
    InsertMenuA(dead_top, 0, MF_BYPOSITION | MF_POPUP | MF_STRING, (UINT_PTR)dead_sub, "sub");
    if (second_item) AppendMenuA(dead_top, MF_STRING, 0x77, "second");
    InsertMenuA(dead_sub, 0, MF_BYPOSITION | MF_STRING, 0x4567, "leaf");
    if (destroy) {
        BOOL first, second;
        SetLastError(0);
        first = DestroyMenu(dead_sub);
        second = DestroyMenu(dead_sub);
        printf("deadsub %s: DestroyMenu(sub)=%d again=%d err=%lu\n", what, first, second, GetLastError());
    }
    dead_show(what);
    dead_keys = keys;
    dead_key_count = count;
    dead_idles = 0;
    SetLastError(0);
    ret = (int)TrackPopupMenu(dead_top, TPM_RETURNCMD, 100, 100, 0, w, NULL);
    printf("deadsub %s: TrackPopupMenu=%#x err=%lu idles=%d\n", what, ret, GetLastError(), dead_idles);
    pump(50);
    dead_show(what);
    if (!destroy) DestroyMenu(dead_sub);
    DestroyMenu(dead_top);
}

static void deadsub(void)
{
    static const WPARAM down_right_return[] = { VK_DOWN, VK_RIGHT, VK_RETURN };
    static const WPARAM down_return[] = { VK_DOWN, VK_RETURN };
    static const WPARAM down_right[] = { VK_DOWN, VK_RIGHT };
    static const WPARAM down_only[] = { VK_DOWN };
    HWND w = plain_window(dead_proc, "gui2261b_dead", 200);
    SetForegroundWindow(w);
    pump(100);
    dead_case(w, "live submenu, down right return", FALSE, FALSE, down_right_return, 3);
    dead_case(w, "destroyed submenu, down right return", TRUE, FALSE, down_right_return, 3);
    dead_case(w, "destroyed submenu, down return", TRUE, FALSE, down_return, 2);
    dead_case(w, "destroyed submenu, down right", TRUE, FALSE, down_right, 2);
    dead_case(w, "destroyed submenu, down", TRUE, FALSE, down_only, 1);
    dead_case(w, "destroyed submenu and a second item, down right return", TRUE, TRUE, down_right_return, 3);
    dead_case(w, "live submenu, down return", FALSE, FALSE, down_return, 2);
    DestroyWindow(w);
}

/* ── SetWindowLong / GetWindowLong of the pointer-sized window values ── */

static void winlong(void)
{
    static const int indexes[] = { GWLP_WNDPROC, GWLP_HINSTANCE, GWLP_HWNDPARENT, GWLP_ID, GWLP_USERDATA, GWL_STYLE, GWL_EXSTYLE };
    static const char *names[] = { "GWLP_WNDPROC", "GWLP_HINSTANCE", "GWLP_HWNDPARENT", "GWLP_ID", "GWLP_USERDATA", "GWL_STYLE", "GWL_EXSTYLE" };
    HWND w = plain_window(DefWindowProcA, "gui2261b_long", 200);
    int i, wide;
    for (i = 0; i < 7; i++) {
        for (wide = 0; wide < 2; wide++) {
            LONG_PTR before = GetWindowLongPtrA(w, indexes[i]), after;
            LONG got, old;
            DWORD get_err, set_err;
            SetLastError(MARK);
            got = wide ? GetWindowLongW(w, indexes[i]) : GetWindowLongA(w, indexes[i]);
            get_err = GetLastError();
            SetLastError(MARK);
            old = wide ? SetWindowLongW(w, indexes[i], 0x12345678) : SetWindowLongA(w, indexes[i], 0x12345678);
            set_err = GetLastError();
            after = GetWindowLongPtrA(w, indexes[i]);
            SetWindowLongPtrA(w, indexes[i], before);
            printf("winlong %s %c: GetWindowLong is the value's low half=%d zero=%d err=%#lx; SetWindowLong gave the old low half=%d zero=%d err=%#lx changed=%d\n",
                   names[i], wide ? 'W' : 'A', got == (LONG)before, got == 0, get_err, old == (LONG)before, old == 0, set_err, after != before);
        }
    }
    SetLastError(MARK);
    printf("winlong GetWindowWord GWLP_WNDPROC: zero=%d err=%#lx\n", GetWindowWord(w, GWLP_WNDPROC) == 0, GetLastError());
    SetLastError(MARK);
    printf("winlong GetWindowWord GWLP_HWNDPARENT: zero=%d err=%#lx\n", GetWindowWord(w, GWLP_HWNDPARENT) == 0, GetLastError());
    DestroyWindow(w);
}

/* ── PeekMessage's window filter: -1, 1 and other values that are no window ── */

static void peekfilter(void)
{
    static const INT_PTR filters[] = { -1, 1, 2, 0xfffe, 0x00abcde0, -2 };
    HWND w = plain_window(DefWindowProcA, "gui2261b_peek", 200);
    MSG m;
    int i;
    pump(50);
    for (i = 0; i < 6; i++) {
        BOOL ok;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
        PostThreadMessageA(GetCurrentThreadId(), WM_USER + 1, 0, 0);
        PostMessageA(w, WM_USER + 2, 0, 0);
        memset(&m, 0, sizeof m);
        SetLastError(MARK);
        ok = PeekMessageA(&m, (HWND)filters[i], 0, 0, PM_REMOVE);
        printf("peekfilter %#lx, a thread message and a window's waiting: ok=%d message=%#x for=%s err=%#lx\n", (unsigned long)(ULONG_PTR)filters[i] & 0xffffffff, ok, m.message,
               m.hwnd == w ? "the window" : m.hwnd == NULL ? "NULL" : "other", GetLastError());
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
        PostMessageA(w, WM_USER + 2, 0, 0);
        memset(&m, 0, sizeof m);
        SetLastError(MARK);
        ok = PeekMessageA(&m, (HWND)filters[i], 0, 0, PM_REMOVE);
        printf("peekfilter %#lx, a window's message alone waiting: ok=%d message=%#x err=%#lx\n", (unsigned long)(ULONG_PTR)filters[i] & 0xffffffff, ok, m.message, GetLastError());
    }
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) { }
    DestroyWindow(w);
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    gdi32 = GetModuleHandleA("gdi32.dll");
    user32 = GetModuleHandleA("user32.dll");
    ntdll = GetModuleHandleA("ntdll.dll");
    if (!strncmp(s, "handles", 7)) handles(s);
    else if (!strcmp(s, "menu")) menus();
    else if (!strcmp(s, "icons")) icons();
    else if (!strcmp(s, "dlgname")) dlgname();
    else if (!strcmp(s, "input")) lookup_input();
    else if (!strcmp(s, "devprop")) devprop();
    else if (!strcmp(s, "deadsub")) deadsub();
    else if (!strcmp(s, "winlong")) winlong();
    else if (!strcmp(s, "peekfilter")) peekfilter();
#ifdef _WIN64
    else if (!strcmp(s, "internal")) lookup_internal();
    else if (!strcmp(s, "dpi") || !strncmp(s, "dpiset:", 7)) lookup_dpi(s);
#else
    else if (!strcmp(s, "internal") || !strcmp(s, "dpi") || !strncmp(s, "dpiset:", 7)) printf("lookup %s: 64-bit only\n", s);
#endif
    else {
        printf("unknown section\n");
        return 2;
    }
    return 0;
}
