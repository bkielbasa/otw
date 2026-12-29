/* The programs of the system folders that programs ask the existence or
 * version of (#2741): which of them each folder has, their attributes and
 * their version resource's numbers. Prints numbers only. */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#pragma comment(lib, "version.lib")
#pragma comment(lib, "comctl32.lib")
#pragma comment(lib, "user32.lib")
#ifdef COMCTL6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#pragma comment(linker, "/manifest:embed")
#endif

static const wchar_t *const NAMES[] = {
    L"bcdboot.exe", L"bcdedit.exe", L"explorer.exe", L"reg.exe", L"regedit.exe",
    L"taskkill.exe", L"tasklist.exe", L"schtasks.exe", L"dism.exe", L"diskpart.exe",
    L"format.com", L"attrib.exe", L"xcopy.exe", L"icacls.exe", L"where.exe",
    L"findstr.exe", L"shutdown.exe", L"mshta.exe", L"wscript.exe", L"cscript.exe",
    L"svchost.exe", L"WindowsPowerShell\\v1.0\\powershell.exe",
};

static void one(const char *folder, const wchar_t *directory, const wchar_t *name)
{
    wchar_t path[MAX_PATH];
    DWORD attributes, size, handle = 0;
    UINT length = 0;
    void *block;
    VS_FIXEDFILEINFO *fixed = NULL;

    swprintf(path, MAX_PATH, L"%ls\\%ls", directory, name);
    attributes = GetFileAttributesW(path);
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        printf("%s %ls: absent, error %lu\n", folder, name, GetLastError());
        return;
    }
    size = GetFileVersionInfoSizeW(path, &handle);
    if (!size) {
        printf("%s %ls: attributes 0x%lX, no version, error %lu\n", folder, name, attributes, GetLastError());
        return;
    }
    block = malloc(size);
    if (!GetFileVersionInfoW(path, 0, size, block) || !VerQueryValueW(block, L"\\", (void **)&fixed, &length)) {
        printf("%s %ls: attributes 0x%lX, version unread, error %lu\n", folder, name, attributes, GetLastError());
    } else {
        printf("%s %ls: attributes 0x%lX, version %u.%u.%u.%u, flags 0x%lX, os 0x%lX, type %lu\n", folder, name, attributes,
               HIWORD(fixed->dwFileVersionMS), LOWORD(fixed->dwFileVersionMS), HIWORD(fixed->dwFileVersionLS),
               LOWORD(fixed->dwFileVersionLS), fixed->dwFileFlags, fixed->dwFileOS, fixed->dwFileType);
    }
    free(block);
}

/* `toolbar`: what TB_GETIDEALSIZE answers, which Rufus 4.16 sizes its
 * toolbars by. Buttons with the standard small images and no text. */
static HWND bar(DWORD style, int width, int count)
{
    TBBUTTON button;
    HWND parent = CreateWindowW(L"Static", L"", WS_OVERLAPPEDWINDOW, 0, 0, 600, 300, NULL, NULL, NULL, NULL);
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER | style,
                              0, 0, width, 60, parent, NULL, GetModuleHandleW(NULL), NULL);
    TBADDBITMAP standard = { HINST_COMMCTRL, IDB_STD_SMALL_COLOR };
    int i;

    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&standard);
    for (i = 0; i < count; i++) {
        ZeroMemory(&button, sizeof button);
        button.iBitmap = i;
        button.idCommand = 100 + i;
        button.fsState = TBSTATE_ENABLED;
        SendMessageW(tb, TB_ADDBUTTONSW, 1, (LPARAM)&button);
    }
    return tb;
}

static void separator(HWND tb, int at)
{
    TBBUTTON button;
    ZeroMemory(&button, sizeof button);
    button.fsStyle = BTNS_SEP;
    SendMessageW(tb, TB_INSERTBUTTONW, at, (LPARAM)&button);
}

static void ideal(const char *name, HWND tb)
{
    SIZE width = { -7, -7 }, height = { -7, -7 }, max = { -7, -7 };
    RECT rect = { 0, 0, 0, 0 };
    int count = (int)SendMessageW(tb, TB_BUTTONCOUNT, 0, 0), i, right = 0, bottom = 0;
    LRESULT got_width = SendMessageW(tb, TB_GETIDEALSIZE, FALSE, (LPARAM)&width);
    LRESULT got_height = SendMessageW(tb, TB_GETIDEALSIZE, TRUE, (LPARAM)&height);

    SendMessageW(tb, TB_GETMAXSIZE, 0, (LPARAM)&max);
    for (i = 0; i < count; i++) {
        if (!SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&rect))
            continue;
        if (rect.right > right) right = rect.right;
        if (rect.bottom > bottom) bottom = rect.bottom;
    }
    printf("%s: width %d %ld,%ld; height %d %ld,%ld; max %ld,%ld; items %d,%d; button 0x%lX\n", name,
           (int)got_width, width.cx, width.cy, (int)got_height, height.cx, height.cy, max.cx, max.cy, right, bottom,
           (unsigned long)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0));
}

static void toolbar(void)
{
    INITCOMMONCONTROLSEX init = { sizeof init, ICC_BAR_CLASSES };
    HWND tb;

    InitCommonControlsEx(&init);
    ideal("none", bar(TBSTYLE_FLAT, 500, 0));
    ideal("four", bar(TBSTYLE_FLAT, 500, 4));
    ideal("four narrow", bar(TBSTYLE_FLAT, 7, 4));
    ideal("four wrapable narrow", bar(TBSTYLE_FLAT | TBSTYLE_WRAPABLE, 50, 4));
    ideal("four list", bar(TBSTYLE_FLAT | TBSTYLE_LIST, 500, 4));
    tb = bar(TBSTYLE_FLAT, 500, 4);
    separator(tb, 2);
    ideal("separator in the middle", tb);
    tb = bar(TBSTYLE_FLAT, 500, 4);
    separator(tb, 4);
    ideal("separator last", tb);
    tb = bar(TBSTYLE_FLAT, 500, 4);
    SendMessageW(tb, TB_HIDEBUTTON, 103, TRUE);
    ideal("last hidden", tb);
    tb = bar(TBSTYLE_FLAT, 500, 4);
    SendMessageW(tb, TB_SETINDENT, 10, 0);
    ideal("indent 10", tb);
    tb = bar(TBSTYLE_FLAT, 500, 4);
    SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELPARAM(40, 30));
    ideal("size 40x30", tb);
    tb = bar(TBSTYLE_FLAT, 500, 4);
    SendMessageW(tb, TB_SETPADDING, 0, MAKELPARAM(10, 8));
    ideal("padding 10x8 after", tb);
}

int main(int argc, char **argv)
{
    wchar_t windows[MAX_PATH], system[MAX_PATH], wow64[MAX_PATH];
    unsigned i;
    void *old = NULL;

    if (argc > 1 && !strcmp(argv[1], "toolbar")) {
        toolbar();
        return 0;
    }
    GetWindowsDirectoryW(windows, MAX_PATH);
    swprintf(system, MAX_PATH, L"%ls\\System32", windows);
    swprintf(wow64, MAX_PATH, L"%ls\\SysWOW64", windows);
    /* A 32-bit build sees the real System32 too. */
    Wow64DisableWow64FsRedirection(&old);
    for (i = 0; i < sizeof NAMES / sizeof *NAMES; i++) {
        one("windows", windows, NAMES[i]);
        one("system32", system, NAMES[i]);
        one("syswow64", wow64, NAMES[i]);
    }
    return 0;
}
