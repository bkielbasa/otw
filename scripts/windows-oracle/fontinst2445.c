/* What installing a font leaves behind on Windows (#2445): the registry
 * value and the file of a per-user and an all-users install made through
 * the shell's own verbs on a font file, and what AddFontResource alone
 * does. Names and numbers only; the user's folders are printed as
 * %LOCALAPPDATA% and %WINDIR%.
 *
 *   fontinst2445 menu FILE            the verbs of FILE's context menu
 *   fontinst2445 invoke FILE user|all invoke "Install" / "Install for all users"
 *   fontinst2445 snap WORD            the Fonts values, files and families with WORD
 *   fontinst2445 add FILE WORD        AddFontResourceW, WM_FONTCHANGE, RemoveFontResourceW
 *
 * cl /nologo /W3 fontinst2445.c user32.lib gdi32.lib advapi32.lib shell32.lib ole32.lib
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <shlwapi.h>
#include <stdio.h>
#include <wchar.h>

static const wchar_t *FONTS_KEY = L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";

static int has(const wchar_t *text, const wchar_t *word) {
    size_t n = wcslen(word), i;
    for (i = 0; text[i]; i++)
        if (_wcsnicmp(text + i, word, n) == 0) return 1;
    return 0;
}

/* A path with the user's and Windows' folders named, not spelled. */
static void show_path(const wchar_t *path) {
    wchar_t local[MAX_PATH] = L"", windir[MAX_PATH] = L"";
    GetEnvironmentVariableW(L"LOCALAPPDATA", local, MAX_PATH);
    GetWindowsDirectoryW(windir, MAX_PATH);
    if (local[0] && _wcsnicmp(path, local, wcslen(local)) == 0)
        wprintf(L"%%LOCALAPPDATA%%%ls", path + wcslen(local));
    else if (windir[0] && _wcsnicmp(path, windir, wcslen(windir)) == 0)
        wprintf(L"%%WINDIR%%%ls", path + wcslen(windir));
    else
        wprintf(L"%ls", path);
}

static void values(HKEY root, const wchar_t *root_name, const wchar_t *word) {
    HKEY key;
    DWORD index, found = 0;
    LONG opened = RegOpenKeyExW(root, FONTS_KEY, 0, KEY_READ, &key);
    if (opened != ERROR_SUCCESS) {
        wprintf(L"%ls Fonts: open error %ld\n", root_name, opened);
        return;
    }
    for (index = 0;; index++) {
        wchar_t name[512], data[1024];
        DWORD name_len = 512, data_len = sizeof(data) - sizeof(wchar_t), type = 0;
        LONG got = RegEnumValueW(key, index, name, &name_len, NULL, &type, (BYTE *)data, &data_len);
        if (got == ERROR_NO_MORE_ITEMS) break;
        if (got != ERROR_SUCCESS) continue;
        data[data_len / sizeof(wchar_t)] = 0;
        if (type != REG_SZ || (!has(name, word) && !has(data, word))) continue;
        wprintf(L"%ls Fonts: \"%ls\" type %lu = \"", root_name, name, type);
        show_path(data);
        wprintf(L"\"\n");
        found++;
    }
    wprintf(L"%ls Fonts: %lu values with \"%ls\"\n", root_name, found, word);
    RegCloseKey(key);
}

static void files(const wchar_t *folder, const wchar_t *word) {
    wchar_t pattern[MAX_PATH];
    WIN32_FIND_DATAW entry;
    HANDLE find;
    DWORD found = 0;
    swprintf(pattern, MAX_PATH, L"%ls\\*", folder);
    find = FindFirstFileW(pattern, &entry);
    if (find != INVALID_HANDLE_VALUE) {
        do {
            if (!has(entry.cFileName, word)) continue;
            show_path(folder);
            wprintf(L"\\%ls: %lu bytes, attributes 0x%lx\n", entry.cFileName, entry.nFileSizeLow, entry.dwFileAttributes);
            found++;
        } while (FindNextFileW(find, &entry));
        FindClose(find);
    }
    show_path(folder);
    wprintf(L": %lu files with \"%ls\"\n", found, word);
}

static int CALLBACK count_face(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM out) {
    (void)tm;
    wprintf(L"  face \"%ls\" weight %ld italic %d type %lu\n", lf->lfFaceName, lf->lfWeight, lf->lfItalic, type);
    (*(int *)out)++;
    return 1;
}

/* The faces GDI enumerates for the family WORD. */
static int faces(const wchar_t *word) {
    LOGFONTW lf;
    HDC dc = GetDC(NULL);
    int count = 0;
    ZeroMemory(&lf, sizeof(lf));
    lf.lfCharSet = ANSI_CHARSET;
    wcsncpy(lf.lfFaceName, word, LF_FACESIZE - 1);
    EnumFontFamiliesExW(dc, &lf, count_face, (LPARAM)&count, 0);
    ReleaseDC(NULL, dc);
    wprintf(L"EnumFontFamiliesEx \"%ls\": %d faces\n", word, count);
    return count;
}

static void snap(const wchar_t *word) {
    wchar_t local[MAX_PATH] = L"", windir[MAX_PATH] = L"", folder[MAX_PATH];
    values(HKEY_CURRENT_USER, L"HKCU", word);
    values(HKEY_LOCAL_MACHINE, L"HKLM", word);
    GetEnvironmentVariableW(L"LOCALAPPDATA", local, MAX_PATH);
    swprintf(folder, MAX_PATH, L"%ls\\Microsoft\\Windows\\Fonts", local);
    files(folder, word);
    GetWindowsDirectoryW(windir, MAX_PATH);
    swprintf(folder, MAX_PATH, L"%ls\\Fonts", windir);
    files(folder, word);
    faces(word);
}

/* FILE's context menu, as the shell builds it. */
static IContextMenu *menu_of(const wchar_t *file, HMENU menu) {
    PIDLIST_ABSOLUTE pidl = NULL;
    IShellFolder *parent = NULL;
    PCUITEMID_CHILD child = NULL;
    IContextMenu *context = NULL;
    HRESULT hr = SHParseDisplayName(file, NULL, &pidl, 0, NULL);
    if (FAILED(hr)) {
        wprintf(L"SHParseDisplayName: 0x%08lx\n", hr);
        return NULL;
    }
    hr = SHBindToParent(pidl, &IID_IShellFolder, (void **)&parent, &child);
    if (FAILED(hr)) {
        wprintf(L"SHBindToParent: 0x%08lx\n", hr);
        return NULL;
    }
    hr = IShellFolder_GetUIObjectOf(parent, NULL, 1, &child, &IID_IContextMenu, NULL, (void **)&context);
    if (FAILED(hr)) {
        wprintf(L"GetUIObjectOf: 0x%08lx\n", hr);
        return NULL;
    }
    hr = IContextMenu_QueryContextMenu(context, menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXTENDEDVERBS);
    if (FAILED(hr)) {
        wprintf(L"QueryContextMenu: 0x%08lx\n", hr);
        return NULL;
    }
    return context;
}

/* The canonical verb of the menu's item `position` (empty when none), and its id. */
static UINT verb_at(IContextMenu *context, HMENU menu, int position, wchar_t *verb, wchar_t *text) {
    MENUITEMINFOW info;
    ZeroMemory(&info, sizeof(info));
    info.cbSize = sizeof(info);
    info.fMask = MIIM_ID | MIIM_FTYPE | MIIM_STRING | MIIM_SUBMENU;
    info.dwTypeData = text;
    info.cch = 127;
    verb[0] = 0;
    text[0] = 0;
    if (!GetMenuItemInfoW(menu, position, TRUE, &info) || (info.fType & MFT_SEPARATOR) || info.hSubMenu || info.wID < 1 || info.wID > 0x7FFF) return 0;
    if (FAILED(IContextMenu_GetCommandString(context, info.wID - 1, GCS_VERBW, NULL, (char *)verb, 127))) verb[0] = 0;
    return info.wID;
}

static int list_menu(const wchar_t *file) {
    HMENU menu = CreatePopupMenu();
    IContextMenu *context = menu_of(file, menu);
    int count, position;
    if (!context) return 1;
    count = GetMenuItemCount(menu);
    for (position = 0; position < count; position++) {
        wchar_t verb[128], text[128];
        if (verb_at(context, menu, position, verb, text)) wprintf(L"verb \"%ls\" text \"%ls\"\n", verb, text);
    }
    wprintf(L"menu: %d items\n", count);
    return 0;
}

static int invoke(const wchar_t *file, const wchar_t *which) {
    HMENU menu = CreatePopupMenu();
    IContextMenu *context = menu_of(file, menu);
    int count, position, all = _wcsicmp(which, L"all") == 0;
    if (!context) return 1;
    count = GetMenuItemCount(menu);
    for (position = 0; position < count; position++) {
        wchar_t verb[128], text[128];
        UINT id = verb_at(context, menu, position, verb, text);
        wchar_t plain[128];
        int from, to = 0;
        /* The two install items have no canonical verb (run 52296419488):
         * they are found by their text, its accelerator mark dropped. */
        for (from = 0; text[from]; from++)
            if (text[from] != L'&') plain[to++] = text[from];
        plain[to] = 0;
        if (!id || _wcsicmp(plain, all ? L"Install for all users" : L"Install") != 0) continue;
        wcscpy(verb, plain);
        {
            CMINVOKECOMMANDINFO command;
            HRESULT hr;
            ZeroMemory(&command, sizeof(command));
            command.cbSize = sizeof(command);
            command.fMask = CMIC_MASK_FLAG_NO_UI | CMIC_MASK_NOASYNC;
            command.lpVerb = MAKEINTRESOURCEA(id - 1);
            command.nShow = SW_SHOWNORMAL;
            hr = IContextMenu_InvokeCommand(context, &command);
            wprintf(L"invoke \"%ls\": 0x%08lx\n", verb, hr);
            /* The install may finish on another thread. */
            {
                MSG msg;
                DWORD until = GetTickCount() + 8000;
                while ((int)(until - GetTickCount()) > 0) {
                    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
                    Sleep(50);
                }
            }
            return 0;
        }
    }
    wprintf(L"invoke %ls: no such verb\n", which);
    return 1;
}

static int add(const wchar_t *file, const wchar_t *word) {
    DWORD_PTR answer = 0;
    int added = AddFontResourceW(file);
    LRESULT sent;
    wprintf(L"AddFontResourceW: %d\n", added);
    snap(word);
    sent = SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, 0, 0, SMTO_ABORTIFHUNG, 1000, &answer);
    wprintf(L"WM_FONTCHANGE broadcast: %d\n", sent != 0);
    wprintf(L"AddFontResourceW again: %d\n", AddFontResourceW(file));
    wprintf(L"RemoveFontResourceW: %d\n", RemoveFontResourceW(file));
    faces(word);
    wprintf(L"RemoveFontResourceW again: %d\n", RemoveFontResourceW(file));
    faces(word);
    wprintf(L"RemoveFontResourceW a third time: %d\n", RemoveFontResourceW(file));
    return 0;
}

int wmain(int argc, wchar_t **argv) {
    OSVERSIONINFOW version;
    HKEY key;
    wchar_t build[32] = L"";
    DWORD size = sizeof(build);
    (void)version;
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", 0, KEY_READ, &key) == ERROR_SUCCESS) {
        RegQueryValueExW(key, L"CurrentBuild", NULL, NULL, (BYTE *)build, &size);
        RegCloseKey(key);
    }
    if (argc < 3) return 2;
    wprintf(L"== %ls %ls%ls%ls (build %ls, %d-bit)\n", argv[1], PathFindFileNameW(argv[2]), argc > 3 ? L" " : L"", argc > 3 ? argv[3] : L"", build, (int)sizeof(void *) * 8);
    if (FAILED(CoInitializeEx(NULL, COINIT_APARTMENTTHREADED))) return 3;
    if (_wcsicmp(argv[1], L"menu") == 0) return list_menu(argv[2]);
    if (_wcsicmp(argv[1], L"invoke") == 0 && argc > 3) return invoke(argv[2], argv[3]);
    if (_wcsicmp(argv[1], L"snap") == 0) return snap(argv[2]), 0;
    if (_wcsicmp(argv[1], L"add") == 0 && argc > 3) return add(argv[2], argv[3]);
    return 2;
}
