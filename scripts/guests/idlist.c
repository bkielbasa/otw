/* IDLIST.EXE: a program that takes the shell's items as Explorer's
 * clients do, by their ID lists (#663): `Shell IDList Array`
 * (CFSTR_SHELLIDLIST, a CIDA) from a drag dropped on its window or from
 * the clipboard, each item's list combined with its folder's
 * (ILCombine) and resolved with SHGetPathFromIDListW, and with
 * SHBindToParent + IShellFolder::GetDisplayNameOf, as file dialogs and
 * shell extensions do.
 *
 *   IDLIST.EXE test   checks ILCreateFromPathW, SHBindToParent and
 *                     GetDisplayNameOf without the shell (headless runner),
 *                     Unicode names in the file functions (#706), a
 *                     Unicode path on a command line (#726) and in the
 *                     registry and INI files (#728)
 *   IDLIST.EXE open FILE
 *                     opens FILE as its command line names it (#726):
 *                     GetCommandLineW and CommandLineToArgvW whole
 *   IDLIST.EXE        a window that takes drops: DragOver answers as
 *                     Explorer's targets do (Alt or Ctrl+Shift: link,
 *                     else copy); named IDLINK.EXE it always asks for
 *                     DROPEFFECT_LINK. A click reads the clipboard.
 *
 * Every line goes to the console, the window and C:\OTW\IDLIST.LOG, in
 * UTF-8 (names the code page cannot say, #703).
 *
 * OTW's unit tests of what `test` checks, without the program:
 * `idlist_guest_checks_lists_resolve_through_their_parent_folder`
 * (crates/otw-win32-core/src/win32/shellfolder.rs),
 * `idlist_guest_unicode_files_steps` (crt.rs), and the command line's,
 * registry's and INI file's in sync.rs, registry.rs and profile.rs. */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#define LINES 18
static HWND window;
static WCHAR lines[LINES][160];
static int line_count;
static int always_link;
static UINT cf_idlist, cf_effect;
static int failures;

static void say(const char *format, ...) {
    char text[512];
    va_list args;
    va_start(args, format);
    vsnprintf(text, sizeof text, format, args);
    va_end(args);
    printf("%s\n", text);
    fflush(stdout);
    FILE *log = fopen("C:\\OTW\\IDLIST.LOG", "a");
    if (log) {
        fprintf(log, "%s\n", text);
        fclose(log);
    }
    if (line_count == LINES) {
        memmove(lines[0], lines[1], sizeof lines[0] * (LINES - 1));
        line_count--;
    }
    MultiByteToWideChar(CP_UTF8, 0, text, -1, lines[line_count++], 160);
    if (window)
        InvalidateRect(window, NULL, TRUE);
}

/* UTF-16 as UTF-8, for the log. */
static void utf8(const WCHAR *text, char *out, int size) {
    if (!WideCharToMultiByte(CP_UTF8, 0, text, -1, out, size, NULL, NULL))
        snprintf(out, size, "(?)");
}

/* A STRRET as UTF-16 (its three kinds). */
static void strret_wide(STRRET *s, LPCITEMIDLIST item, WCHAR *out, int count) {
    switch (s->uType) {
    case STRRET_WSTR:
        lstrcpynW(out, s->pOleStr, count);
        CoTaskMemFree(s->pOleStr);
        break;
    case STRRET_OFFSET:
        MultiByteToWideChar(CP_ACP, 0, (const char *)item + s->uOffset, -1, out, count);
        break;
    case STRRET_CSTR:
        MultiByteToWideChar(CP_ACP, 0, s->cStr, -1, out, count);
        break;
    default:
        _snwprintf(out, count, L"(STRRET type %u)", s->uType);
    }
}

/* A STRRET as UTF-8. */
static void strret_text(STRRET *s, LPCITEMIDLIST item, char *out, int size) {
    WCHAR wide[MAX_PATH * 2];
    strret_wide(s, item, wide, MAX_PATH * 2);
    utf8(wide, out, size);
}

/* An absolute ID list resolved both ways. */
static void resolve(const char *label, LPITEMIDLIST full) {
    WCHAR wide[MAX_PATH];
    char path[MAX_PATH * 2] = "(none)", parsing[MAX_PATH * 2] = "(none)", name[MAX_PATH] = "(none)";
    if (SHGetPathFromIDListW(full, wide))
        utf8(wide, path, sizeof path);
    IShellFolder *folder = NULL;
    LPCITEMIDLIST last = NULL;
    HRESULT hr = SHBindToParent(full, &IID_IShellFolder, (void **)&folder, &last);
    if (hr == S_OK && folder) {
        STRRET s;
        if (IShellFolder_GetDisplayNameOf(folder, last, SHGDN_FORPARSING, &s) == S_OK)
            strret_text(&s, last, parsing, sizeof parsing);
        if (IShellFolder_GetDisplayNameOf(folder, last, SHGDN_INFOLDER, &s) == S_OK)
            strret_text(&s, last, name, sizeof name);
        IShellFolder_Release(folder);
    }
    say("%s path %s; SHBindToParent 0x%lx, parsing %s, name %s", label, path, (unsigned long)hr, parsing, name);
}

/* The items of a CIDA. */
static void resolve_cida(const char *what, const CIDA *cida) {
    say("%s: Shell IDList Array of %u items", what, cida->cidl);
    LPCITEMIDLIST parent = (LPCITEMIDLIST)((const BYTE *)cida + cida->aoffset[0]);
    for (UINT i = 0; i < cida->cidl && i < 8; i++) {
        LPCITEMIDLIST child = (LPCITEMIDLIST)((const BYTE *)cida + cida->aoffset[i + 1]);
        LPITEMIDLIST full = ILCombine(parent, child);
        char label[32];
        snprintf(label, sizeof label, "  item %u:", i);
        resolve(label, full);
        ILFree(full);
    }
}

/* What a data object offers: its ID lists, its CF_HDROP. */
static void read_data(const char *what, IDataObject *data) {
    FORMATETC format = {(CLIPFORMAT)cf_idlist, NULL, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    STGMEDIUM medium;
    if (IDataObject_GetData(data, &format, &medium) == S_OK) {
        CIDA *cida = GlobalLock(medium.hGlobal);
        if (cida)
            resolve_cida(what, cida);
        GlobalUnlock(medium.hGlobal);
        ReleaseStgMedium(&medium);
    } else {
        say("%s: no Shell IDList Array", what);
    }
    format.cfFormat = CF_HDROP;
    if (IDataObject_GetData(data, &format, &medium) == S_OK) {
        WCHAR first[MAX_PATH] = L"";
        UINT count = DragQueryFileW((HDROP)medium.hGlobal, 0xFFFFFFFF, NULL, 0);
        DragQueryFileW((HDROP)medium.hGlobal, 0, first, MAX_PATH);
        char text[MAX_PATH * 3];
        utf8(first, text, sizeof text);
        say("%s: CF_HDROP of %u, first %s", what, count, text);
        ReleaseStgMedium(&medium);
    }
    format.cfFormat = (CLIPFORMAT)cf_effect;
    if (IDataObject_GetData(data, &format, &medium) == S_OK) {
        DWORD *effect = GlobalLock(medium.hGlobal);
        say("%s: Preferred DropEffect %lu", what, effect ? (unsigned long)*effect : 0ul);
        GlobalUnlock(medium.hGlobal);
        ReleaseStgMedium(&medium);
    }
}

/* ── The drop target ─────────────────────────────────────────────────── */

typedef struct { IDropTarget target; LONG refs; DWORD last; } Target;

static HRESULT STDMETHODCALLTYPE t_query(IDropTarget *this, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IDropTarget)) {
        *out = this;
        IDropTarget_AddRef(this);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE t_addref(IDropTarget *this) { return InterlockedIncrement(&((Target *)this)->refs); }
static ULONG STDMETHODCALLTYPE t_release(IDropTarget *this) { return InterlockedDecrement(&((Target *)this)->refs); }

/* What this target does: link when asked to (IDLINK.EXE), or with Alt or
 * Ctrl+Shift; else copy. */
static DWORD choose(DWORD keys, DWORD allowed) {
    DWORD wanted = DROPEFFECT_COPY;
    if (always_link || (keys & MK_ALT) || ((keys & MK_CONTROL) && (keys & MK_SHIFT)))
        wanted = DROPEFFECT_LINK;
    return wanted & allowed;
}

static HRESULT STDMETHODCALLTYPE t_enter(IDropTarget *this, IDataObject *data, DWORD keys, POINTL at, DWORD *effect) {
    FORMATETC format = {(CLIPFORMAT)cf_idlist, NULL, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    int idlist = IDataObject_QueryGetData(data, &format) == S_OK;
    format.cfFormat = CF_HDROP;
    int hdrop = IDataObject_QueryGetData(data, &format) == S_OK;
    DWORD allowed = *effect;
    *effect = choose(keys, allowed);
    ((Target *)this)->last = *effect;
    say("DragEnter: keys 0x%lx, allowed %lu, Shell IDList Array %s, CF_HDROP %s: %lu", (unsigned long)keys, (unsigned long)allowed,
        idlist ? "yes" : "no", hdrop ? "yes" : "no", (unsigned long)*effect);
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_over(IDropTarget *this, DWORD keys, POINTL at, DWORD *effect) {
    *effect = choose(keys, *effect);
    if (*effect != ((Target *)this)->last)
        say("DragOver: keys 0x%lx: %lu", (unsigned long)keys, (unsigned long)*effect);
    ((Target *)this)->last = *effect;
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_leave(IDropTarget *this) {
    say("DragLeave");
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_drop(IDropTarget *this, IDataObject *data, DWORD keys, POINTL at, DWORD *effect) {
    DWORD allowed = *effect;
    *effect = choose(keys, allowed);
    say("Drop: keys 0x%lx, allowed %lu: effect %lu", (unsigned long)keys, (unsigned long)allowed, (unsigned long)*effect);
    read_data("drop", data);
    return S_OK;
}

static IDropTargetVtbl target_vtbl = {t_query, t_addref, t_release, t_enter, t_over, t_leave, t_drop};
static Target target = {{&target_vtbl}, 1, 0};

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        for (int i = 0; i < line_count; i++)
            TextOutW(dc, 6, 4 + i * 18, lines[i], lstrlenW(lines[i]));
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_LBUTTONDOWN: {
        IDataObject *data = NULL;
        if (OleGetClipboard(&data) == S_OK && data) {
            read_data("clipboard", data);
            IDataObject_Release(data);
        } else {
            say("clipboard: nothing");
        }
        return 0;
    }
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

/* ── Without the shell ───────────────────────────────────────────────── */

static void check(int ok, const char *what) {
    say("%s: %s", ok ? "ok" : "FAILED", what);
    failures += !ok;
}

/* #703: a name the code page cannot say ("Żółw ąę.txt", which
 * unicode_files makes in C:\OTW\IDLTEST) round-trips through ID lists. */
#define ZOLW L"\u017B\u00F3\u0142w \u0105\u0119.txt"
#define ZOLW_PATH L"C:\\OTW\\IDLTEST\\" ZOLW
/* #706: a folder and files named in Polish, Japanese and an emoji. */
#define UNI_DIR L"C:\\OTW\\IDLTEST\\Za\u017C\u00F3\u0142\u0107 \u6F22\u5B57"
#define UNI_FILE L"g\u0119\u015Bl\u0105 \U0001F422.txt"
#define UNI_MOVED L"\u30B3\u30D4\u30FC.txt"

static int found(const WCHAR *pattern, const WCHAR *name) {
    WIN32_FIND_DATAW data;
    HANDLE find = FindFirstFileW(pattern, &data);
    int seen = 0;
    if (find == INVALID_HANDLE_VALUE)
        return 0;
    do
        seen |= lstrcmpW(data.cFileName, name) == 0;
    while (FindNextFileW(find, &data));
    FindClose(find);
    return seen;
}

static int write_file(const WCHAR *path, const char *text) {
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD written = 0;
    if (file == INVALID_HANDLE_VALUE)
        return 0;
    WriteFile(file, text, (DWORD)strlen(text), &written, NULL);
    CloseHandle(file);
    return written == strlen(text);
}

/* #706: the W file functions take names the code page cannot say whole:
 * make, list, rename, copy, read, load and delete them. */
static void unicode_files(void) {
    WCHAR path[MAX_PATH], other[MAX_PATH], text[MAX_PATH];
    check(write_file(ZOLW_PATH, "x"), "CreateFileW of a Unicode name");
    check(found(L"C:\\OTW\\IDLTEST\\*", ZOLW), "FindFirstFileW lists it whole");
    check(CreateDirectoryW(UNI_DIR, NULL), "CreateDirectoryW of a Polish and Japanese name");
    check(GetFileAttributesW(UNI_DIR) == FILE_ATTRIBUTE_DIRECTORY, "GetFileAttributesW of the folder");
    check(SetCurrentDirectoryW(UNI_DIR), "SetCurrentDirectoryW into it");
    DWORD length = GetCurrentDirectoryW(MAX_PATH, text);
    check(length == (DWORD)lstrlenW(UNI_DIR) && lstrcmpW(text, UNI_DIR) == 0, "GetCurrentDirectoryW gives it whole, its length in UTF-16 units");
    check(write_file(UNI_FILE, "Za\xC5\xBC\xC3\xB3\xC5\x82\xC4\x87"), "CreateFileW of an emoji's name, relative");
    WCHAR *part = NULL;
    length = GetFullPathNameW(UNI_FILE, MAX_PATH, path, &part);
    wsprintfW(other, L"%s\\%s", UNI_DIR, UNI_FILE);
    check(length == (DWORD)lstrlenW(other) && lstrcmpW(path, other) == 0 && part && lstrcmpW(part, UNI_FILE) == 0, "GetFullPathNameW: the whole path and its file part");
    wsprintfW(path, L"%s\\*.txt", UNI_DIR);
    check(found(path, UNI_FILE), "FindFirstFileW finds the emoji's name");
    check(found(L"?\u0119*", UNI_FILE), "'?' in a pattern is one character");
    WIN32_FILE_ATTRIBUTE_DATA data;
    check(GetFileAttributesExW(UNI_FILE, GetFileExInfoStandard, &data) && data.nFileSizeLow == 10, "GetFileAttributesExW: its size");
    check(MoveFileW(UNI_FILE, UNI_MOVED), "MoveFileW to a Japanese name");
    check(GetFileAttributesW(UNI_FILE) == INVALID_FILE_ATTRIBUTES && GetFileAttributesW(UNI_MOVED) != INVALID_FILE_ATTRIBUTES, "it is there by its new name only");
    check(CopyFileW(UNI_MOVED, UNI_FILE, TRUE), "CopyFileW back to the emoji's name");
    HANDLE file = CreateFileW(L"\u30B3\u30D4\u30FC.TXT", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    char bytes[32] = "";
    DWORD read = 0;
    if (file != INVALID_HANDLE_VALUE) {
        ReadFile(file, bytes, sizeof bytes - 1, &read, NULL);
        CloseHandle(file);
    }
    check(read == 10 && memcmp(bytes, "Za\xC5\xBC\xC3\xB3\xC5\x82\xC4\x87", 10) == 0, "CreateFileW reads it back");
    /* A copy of this program by an emoji's name: LoadLibraryExW finds it. */
    WCHAR self[MAX_PATH];
    DWORD self_length = GetModuleFileNameW(NULL, self, MAX_PATH);
    check(self_length > 0 && self_length < MAX_PATH, "GetModuleFileNameW");
    check(CopyFileW(self, L"\U0001F422 \u017C\u00F3\u0142w.dll", FALSE), "CopyFileW of this program to an emoji's name");
    HMODULE module = LoadLibraryExW(L"\U0001F422 \u017C\u00F3\u0142w.dll", NULL, LOAD_LIBRARY_AS_DATAFILE);
    check(module != NULL, "LoadLibraryExW of a DLL named with an emoji");
    if (module)
        FreeLibrary(module);
    char ansi[MAX_PATH];
    check(GetCurrentDirectoryA(MAX_PATH, ansi) > 0 && strchr(ansi, '?') != NULL, "GetCurrentDirectoryA: '?' for what the code page lacks");
    check(DeleteFileW(UNI_FILE) && DeleteFileW(UNI_MOVED) && DeleteFileW(L"\U0001F422 \u017C\u00F3\u0142w.dll"), "DeleteFileW of each");
    check(SetCurrentDirectoryW(L"C:\\OTW"), "SetCurrentDirectoryW out of it");
    check(RemoveDirectoryW(UNI_DIR), "RemoveDirectoryW of the folder");
    check(GetFileAttributesW(UNI_DIR) == INVALID_FILE_ATTRIBUTES, "the folder is gone");
}
static void unicode_names(void) {
    WCHAR wide[MAX_PATH];
    LPITEMIDLIST full = ILCreateFromPathW(ZOLW_PATH);
    check(full != NULL, "ILCreateFromPathW of a Unicode name");
    resolve("unicode:", full);
    check(SHGetPathFromIDListW(full, wide) && lstrcmpW(wide, ZOLW_PATH) == 0, "SHGetPathFromIDListW gives the Unicode path whole");
    char ansi[MAX_PATH], expected[MAX_PATH];
    WideCharToMultiByte(CP_ACP, 0, ZOLW_PATH, -1, expected, MAX_PATH, NULL, NULL);
    check(SHGetPathFromIDListA(full, ansi) && strcmp(ansi, expected) == 0, "SHGetPathFromIDListA gives it in the code page");
    IShellFolder *folder = NULL;
    LPCITEMIDLIST last = NULL;
    if (SHBindToParent(full, &IID_IShellFolder, (void **)&folder, &last) == S_OK && folder) {
        STRRET s;
        WCHAR text[MAX_PATH];
        check(IShellFolder_GetDisplayNameOf(folder, last, SHGDN_FORPARSING, &s) == S_OK, "GetDisplayNameOf a Unicode name");
        strret_wide(&s, last, text, MAX_PATH);
        check(lstrcmpW(text, ZOLW_PATH) == 0, "GetDisplayNameOf for parsing: the Unicode path");
        check(IShellFolder_GetDisplayNameOf(folder, last, SHGDN_INFOLDER, &s) == S_OK, "GetDisplayNameOf in its folder");
        strret_wide(&s, last, text, MAX_PATH);
        check(lstrcmpW(text, ZOLW) == 0, "GetDisplayNameOf in its folder: the Unicode name");
        IShellFolder_Release(folder);
    } else {
        check(0, "SHBindToParent of a Unicode name");
    }
    LPITEMIDLIST parsed = NULL;
    check(SHParseDisplayName(ZOLW_PATH, NULL, &parsed, 0, NULL) == S_OK && parsed, "SHParseDisplayName of a Unicode name");
    check(parsed && SHGetPathFromIDListW(parsed, wide) && lstrcmpW(wide, ZOLW_PATH) == 0, "SHParseDisplayName's list resolves to the Unicode path");
    IShellFolder *desktop = NULL;
    LPITEMIDLIST parsed2 = NULL;
    if (SHGetDesktopFolder(&desktop) == S_OK && desktop) {
        WCHAR name[MAX_PATH];
        lstrcpyW(name, ZOLW_PATH);
        check(IShellFolder_ParseDisplayName(desktop, NULL, NULL, name, NULL, &parsed2, NULL) == S_OK && parsed2, "IShellFolder::ParseDisplayName of a Unicode name");
        check(parsed2 && SHGetPathFromIDListW(parsed2, wide) && lstrcmpW(wide, ZOLW_PATH) == 0, "ParseDisplayName's list resolves to the Unicode path");
        IShellFolder_Release(desktop);
    }
    ILFree(parsed2);
    ILFree(parsed);
    ILFree(full);
}

/* #726: a file named on the command line (`open FILE`), as a program
 * started to open a document gets it: whole from GetCommandLineW. */
#define CMD_FILE L"C:\\OTW\\IDLTEST\\Za\u017C\u00F3\u0142\u0107 \u6F22\u5B57 \U0001F422.txt"
static int open_named(int argc, char **argv) {
    int count = 0;
    WCHAR **args = CommandLineToArgvW(GetCommandLineW(), &count);
    char shown[MAX_PATH * 3] = "";
    if (args && count > 2)
        utf8(args[2], shown, sizeof shown);
    say("open: %s", shown);
    check(args && count == 3 && lstrcmpW(args[2], CMD_FILE) == 0, "GetCommandLineW names the file whole");
    HANDLE file = args && count > 2 ? CreateFileW(args[2], GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL) : INVALID_HANDLE_VALUE;
    char bytes[16] = "";
    DWORD read = 0;
    if (file != INVALID_HANDLE_VALUE) {
        ReadFile(file, bytes, sizeof bytes - 1, &read, NULL);
        CloseHandle(file);
    }
    check(read == 5 && memcmp(bytes, "hello", 5) == 0, "the file the command line names opens");
    char ansi[MAX_PATH * 2], expected[MAX_PATH * 2];
    lstrcpynA(ansi, GetCommandLineA(), sizeof ansi);
    WideCharToMultiByte(CP_ACP, 0, GetCommandLineW(), -1, expected, sizeof expected, NULL, NULL);
    check(strcmp(ansi, expected) == 0 && strchr(ansi, '?') != NULL, "GetCommandLineA: the code page's form");
    /* #777: the C run-time's narrow argv is the same form, best fits
       ("Zaz\xF3lc" for "Za\u017C\u00F3\u0142\u0107" in Windows-1252) and '?'. */
    if (args && count > 2)
        WideCharToMultiByte(CP_ACP, 0, args[2], -1, expected, sizeof expected, NULL, NULL);
    check(argc == 3 && strcmp(argv[2], expected) == 0 && strstr(argv[2], "Zaz") != NULL, "the C run-time's argv: GetCommandLineA's form");
    LocalFree(args);
    say("open: %d failed", failures);
    return failures;
}

/* #726: CreateProcessW of this program with a Unicode path argument: the
 * child opens the file (`open_named`). */
static void unicode_command_line(void) {
    check(write_file(CMD_FILE, "hello"), "CreateFileW of the file to open");
    WCHAR self[MAX_PATH], line[MAX_PATH * 2];
    GetModuleFileNameW(NULL, self, MAX_PATH);
    wsprintfW(line, L"\"%s\" open \"%s\"", self, CMD_FILE);
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    DWORD code = 99;
    if (CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 60000);
        GetExitCodeProcess(pi.hProcess, &code);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    check(code == 0, "CreateProcessW: the child opens the file its command line names");
    DeleteFileW(CMD_FILE);
}

/* #728: strings the W registry functions set come back whole. */
#define REG_KEY L"Software\\OTW IDLIST\\\u017B\u00F3\u0142w \u6F22\u5B57"
#define REG_PATH L"C:\\Programy\\Za\u017C\u00F3\u0142\u0107 \u6F22\u5B57 \U0001F422"
static void unicode_registry(void) {
    HKEY key;
    check(RegCreateKeyExW(HKEY_CURRENT_USER, REG_KEY, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL) == ERROR_SUCCESS, "RegCreateKeyExW of a Unicode name");
    DWORD size = (lstrlenW(REG_PATH) + 1) * 2;
    check(RegSetValueExW(key, L"\u015Acie\u017Cka", 0, REG_SZ, (const BYTE *)REG_PATH, size) == ERROR_SUCCESS, "RegSetValueExW of a Unicode path");
    static const WCHAR multi[] = L"\u017B\u00F3\u0142w\0\u6F22\u5B57\0\U0001F422\0";
    check(RegSetValueExW(key, L"Lista", 0, REG_MULTI_SZ, (const BYTE *)multi, sizeof multi) == ERROR_SUCCESS, "RegSetValueExW of a REG_MULTI_SZ");
    /* (A name the code page has, for the A view below: an A caller
       cannot name "\u015Acie\u017Cka", its form in the code page is "?cie?ka".) */
    check(RegSetValueExW(key, L"Folder", 0, REG_SZ, (const BYTE *)REG_PATH, size) == ERROR_SUCCESS, "RegSetValueExW under a plain name");
    RegCloseKey(key);
    check(RegOpenKeyExW(HKEY_CURRENT_USER, REG_KEY, 0, KEY_READ, &key) == ERROR_SUCCESS, "RegOpenKeyExW by the Unicode name");
    WCHAR text[MAX_PATH];
    DWORD type = 0;
    size = sizeof text;
    check(RegQueryValueExW(key, L"\u015ACIE\u017BKA", NULL, &type, (BYTE *)text, &size) == ERROR_SUCCESS && type == REG_SZ
              && size == (DWORD)(lstrlenW(REG_PATH) + 1) * 2 && lstrcmpW(text, REG_PATH) == 0,
          "RegQueryValueExW gives the path whole");
    WCHAR list[64];
    size = sizeof list;
    check(RegQueryValueExW(key, L"Lista", NULL, &type, (BYTE *)list, &size) == ERROR_SUCCESS && type == REG_MULTI_SZ
              && size == sizeof multi && memcmp(list, multi, sizeof multi) == 0,
          "RegQueryValueExW gives the REG_MULTI_SZ whole");
    char ansi[MAX_PATH], expected[MAX_PATH];
    WideCharToMultiByte(CP_ACP, 0, REG_PATH, -1, expected, sizeof expected, NULL, NULL);
    WCHAR value_name[64];
    DWORD value_length = 64;
    size = sizeof text;
    int listed = 0;
    for (DWORD i = 0; RegEnumValueW(key, i, value_name, &value_length, NULL, &type, (BYTE *)text, &size) == ERROR_SUCCESS; i++) {
        listed |= lstrcmpW(value_name, L"\u015Acie\u017Cka") == 0 && value_length == 7;
        value_length = 64;
        size = sizeof text;
    }
    check(listed, "RegEnumValueW names the value whole");
    RegCloseKey(key);
    HKEY parent;
    int found_key = 0;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\OTW IDLIST", 0, KEY_READ, &parent) == ERROR_SUCCESS) {
        WCHAR sub[64];
        DWORD sub_length = 64;
        for (DWORD i = 0; RegEnumKeyExW(parent, i, sub, &sub_length, NULL, NULL, NULL, NULL) == ERROR_SUCCESS; i++) {
            found_key |= lstrcmpW(sub, L"\u017B\u00F3\u0142w \u6F22\u5B57") == 0;
            sub_length = 64;
        }
        RegCloseKey(parent);
    }
    check(found_key, "RegEnumKeyExW names the key whole");
    /* The A view: the code page's form of the path. */
    check(RegOpenKeyExW(HKEY_CURRENT_USER, REG_KEY, 0, KEY_READ, &key) == ERROR_SUCCESS, "RegOpenKeyExW again");
    size = sizeof ansi;
    check(RegQueryValueExA(key, "Folder", NULL, &type, (BYTE *)ansi, &size) == ERROR_SUCCESS && strcmp(ansi, expected) == 0 && strchr(ansi, '?') != NULL
              && size == strlen(expected) + 1,
          "RegQueryValueExA gives it in the code page");
    RegCloseKey(key);
    check(RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\OTW IDLIST") == ERROR_SUCCESS, "RegDeleteTreeW");
}

/* #728: strings the W profile functions write come back whole. */
#define INI_FILE L"C:\\OTW\\IDLTEST\\\u017C\u00F3\u0142w.ini"
static void unicode_ini(void) {
    check(WritePrivateProfileStringW(L"Ostatnie \u6F22\u5B57", L"Plik1", REG_PATH, INI_FILE), "WritePrivateProfileStringW of a Unicode path");
    check(WritePrivateProfileStringW(L"Ostatnie \u6F22\u5B57", L"\u015Acie\u017Cka", L"\U0001F422", INI_FILE), "WritePrivateProfileStringW of a Unicode key");
    WCHAR text[MAX_PATH];
    DWORD length = GetPrivateProfileStringW(L"Ostatnie \u6F22\u5B57", L"Plik1", L"", text, MAX_PATH, INI_FILE);
    check(length == (DWORD)lstrlenW(REG_PATH) && lstrcmpW(text, REG_PATH) == 0, "GetPrivateProfileStringW gives the path whole");
    length = GetPrivateProfileStringW(L"OSTATNIE \u6F22\u5B57", L"\u015ACIE\u017BKA", L"", text, MAX_PATH, INI_FILE);
    check(lstrcmpW(text, L"\U0001F422") == 0, "GetPrivateProfileStringW by the names in other capitals");
    WCHAR section[MAX_PATH];
    length = GetPrivateProfileSectionW(L"Ostatnie \u6F22\u5B57", section, MAX_PATH, INI_FILE);
    check(length > 6 && memcmp(section, L"Plik1=", 12) == 0 && lstrcmpW(section + 6, REG_PATH) == 0, "GetPrivateProfileSectionW gives the lines whole");
    check(DeleteFileW(INI_FILE), "DeleteFileW of the INI file");
}

static int test(void) {
    CreateDirectoryA("C:\\OTW\\IDLTEST", NULL);
    HANDLE file = CreateFileA("C:\\OTW\\IDLTEST\\a.txt", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(file);
    LPITEMIDLIST full = ILCreateFromPathW(L"C:\\OTW\\IDLTEST\\a.txt");
    check(full != NULL, "ILCreateFromPathW");
    resolve("a.txt:", full);
    IShellFolder *folder = NULL;
    LPCITEMIDLIST last = NULL;
    check(SHBindToParent(full, &IID_IShellFolder, (void **)&folder, &last) == S_OK && folder && last, "SHBindToParent of a file");
    if (folder) {
        STRRET s;
        char text[MAX_PATH * 2] = "";
        check(IShellFolder_GetDisplayNameOf(folder, last, SHGDN_FORPARSING, &s) == S_OK, "GetDisplayNameOf");
        strret_text(&s, last, text, sizeof text);
        check(_stricmp(text, "C:\\OTW\\IDLTEST\\a.txt") == 0, "the parent folder names the file by its path");
        check(ILGetNext(last) == NULL || ILGetNext(last)->mkid.cb == 0, "the last item is the list's last");
        IShellFolder_Release(folder);
    }
    LPITEMIDLIST drive = ILCreateFromPathW(L"C:\\");
    folder = NULL;
    last = NULL;
    check(SHBindToParent(drive, &IID_IShellFolder, (void **)&folder, &last) == S_OK && folder && last == drive, "SHBindToParent of a drive: the desktop");
    if (folder)
        IShellFolder_Release(folder);
    check(SHBindToParent(full, &IID_IDropTarget, (void **)&folder, &last) == E_NOINTERFACE, "SHBindToParent for another interface");
    ILFree(drive);
    ILFree(full);
    unicode_files();
    unicode_names();
    unicode_command_line();
    unicode_registry();
    unicode_ini();
    say("%d failed", failures);
    return failures;
}

int main(int argc, char **argv) {
    OleInitialize(NULL);
    cf_idlist = RegisterClipboardFormatA("Shell IDList Array");
    cf_effect = RegisterClipboardFormatA("Preferred DropEffect");
    if (argc > 1 && strcmp(argv[1], "test") == 0)
        return test();
    if (argc > 1 && strcmp(argv[1], "open") == 0)
        return open_named(argc, argv);
    char me[MAX_PATH];
    GetModuleFileNameA(NULL, me, MAX_PATH);
    always_link = strstr(me, "IDLINK") || strstr(me, "idlink");
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hCursor = LoadCursorA(NULL, (LPCSTR)IDC_ARROW);
    wc.lpszClassName = "IdList";
    RegisterClassA(&wc);
    window = CreateWindowA("IdList", always_link ? "IDLINK: drop here (asks for a link)" : "IDLIST: drop here, click to read the clipboard",
                           WS_OVERLAPPEDWINDOW | WS_VISIBLE, 380, 60, 620, 380, NULL, NULL, wc.hInstance, NULL);
    say("%s ready", always_link ? "IDLINK" : "IDLIST");
    HRESULT hr = RegisterDragDrop(window, &target.target);
    say("RegisterDragDrop 0x%lx", (unsigned long)hr);
    MSG msg;
    while (GetMessageA(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    RevokeDragDrop(window);
    OleUninitialize();
    return 0;
}
