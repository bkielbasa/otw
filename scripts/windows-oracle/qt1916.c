/* What Windows answers for calls KeePassXC 2.8 and OBS Studio 33 make at
 * start (#1916):
 *
 * - vfi-*: GetFileVersionInfoSizeW (and GetFileVersionInfoW) of a bare
 *   file name: where it finds the file. OBS asks for "msvcp140.dll" with
 *   no folder. Cases: a DLL loaded in the process, a DLL in the system
 *   folder not loaded, one only in the program's folder, one only in the
 *   current folder, one only in a folder of PATH, the name without
 *   ".dll", a name with a relative folder, one that is nowhere, a file
 *   with no version resource. The current folder is a fresh temporary
 *   folder, not the program's.
 *
 * - ord-*: which SHELL32 exports ordinals 1 to 12 are (KeePassXC's and
 *   OBS Studio's Qt imports SHELL32 #6), compared with named exports.
 * - stock-*: Qt 6.11's message-box icon: SHGetStockIconInfo(SIID_*, 0)
 *   (the icon's location), then SHDefExtractIconW of that place at 32
 *   pixels and GetIconInfo of what it gave.
 *
 * - fcukp: RtlFormatCurrentUserKeyPath (OBS Studio's chrome_elf.dll):
 *   its text against the token's user SID, lengths, terminator, heap.
 * - sspm: SetSearchPathMode's flags in turn (OBS Studio's helpers).
 *
 * Sizes are printed as nonzero only (they differ between Windows
 * versions); errors as numbers.
 *
 * cl /nologo /W3 /MT qt1916.c version.lib user32.lib advapi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <sddl.h>
#include <stdio.h>
#include <wchar.h>

static void vfi(const char *label, const wchar_t *name)
{
    DWORD handle = 0xdead, size, error, ok = 0;
    SetLastError(0xbeef);
    size = GetFileVersionInfoSizeW(name, &handle);
    error = GetLastError();
    if (size) {
        void *block = malloc(size);
        SetLastError(0xbeef);
        ok = GetFileVersionInfoW(name, 0, size, block);
        free(block);
    }
    printf("vfi-%s size=%s handle=%lu error=%lu info=%lu\n", label, size ? "nonzero" : "0", handle, error, ok);
}

static void copy_to(const wchar_t *from, const wchar_t *folder, const wchar_t *name)
{
    wchar_t to[MAX_PATH];
    swprintf(to, MAX_PATH, L"%s\\%s", folder, name);
    if (!CopyFileW(from, to, FALSE))
        printf("copy %ls failed %lu\n", to, GetLastError());
}

typedef struct {
    USHORT Length;
    USHORT MaximumLength;
    wchar_t *Buffer;
} Counted;
typedef LONG(WINAPI *FormatFn)(Counted *);
typedef void(WINAPI *FreeFn)(Counted *);

/* SetSearchPathMode, which OBS Studio and its get-graphics-offsets helpers
 * call first: each flag combination in order (the last makes the mode
 * permanent, then nothing changes it), the answer and the last error. */
static void search_path_mode(void)
{
    static const DWORD flags[] = { 0, 0x1, 0x10000, 0x10001, 0x8000, 0x2, 0x1 | 0x8000, 0x10000, 0x1, 0x1 | 0x8000 };
    size_t i;
    for (i = 0; i < sizeof(flags) / sizeof(flags[0]); i++) {
        BOOL ok;
        SetLastError(0xbeef);
        ok = SetSearchPathMode(flags[i]);
        printf("sspm %lx ok=%d error=%lu\n", flags[i], ok, ok ? 0 : GetLastError());
    }
}

/* RtlFormatCurrentUserKeyPath, which Chromium's chrome_elf.dll (OBS
 * Studio's browser plugin) calls: the text, set against the token's user
 * SID, the lengths, the terminator, where the buffer is from. */
static void current_user_key(void)
{
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    FormatFn format = (FormatFn)GetProcAddress(ntdll, "RtlFormatCurrentUserKeyPath");
    FreeFn release = (FreeFn)GetProcAddress(ntdll, "RtlFreeUnicodeString");
    Counted text;
    LONG status;
    HANDLE token;
    BYTE user[256];
    DWORD got = 0;
    wchar_t *sid = NULL, expected[300];
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    GetTokenInformation(token, TokenUser, user, sizeof(user), &got);
    ConvertSidToStringSidW(((TOKEN_USER *)user)->User.Sid, &sid);
    swprintf(expected, 300, L"\\REGISTRY\\USER\\%s", sid);
    memset(&text, 0xAB, sizeof(text));
    status = format(&text);
    printf("fcukp status=%08lx same-as-user=%d length-is-text=%d max-minus-length=%d nul=%d heap=%d\n",
        (unsigned long)status,
        text.Buffer && text.Length == wcslen(expected) * 2 && !memcmp(text.Buffer, expected, text.Length),
        text.Buffer && text.Length == wcslen(expected) * 2,
        (int)text.MaximumLength - (int)text.Length,
        text.Buffer && text.MaximumLength > text.Length && text.Buffer[text.Length / 2] == 0,
        text.Buffer && HeapValidate(GetProcessHeap(), 0, text.Buffer));
    if (text.Buffer) {
        wchar_t prefix[32] = { 0 };
        wcsncpy(prefix, text.Buffer, 15);
        printf("fcukp prefix=%ls\n", prefix);
    }
    release(&text);
    printf("fcukp freed length=%d max=%d buffer=%s\n", text.Length, text.MaximumLength, text.Buffer ? "nonzero" : "0");
    LocalFree(sid);
}

static void ordinals(void)
{
    static const char *names[] = {
        "SHDefExtractIconW", "SHDefExtractIconA", "SHChangeNotifyRegister", "SHChangeNotifyDeregister",
        "SHGetStockIconInfo", "ExtractIconExW", "SHGetFileInfoW", "SHGetImageList", "ILFree", "ILClone",
        "SHGetSpecialFolderLocation", "SHGetPathFromIDListW", "SHBrowseForFolderW", "Shell_NotifyIconW",
    };
    HMODULE shell = LoadLibraryW(L"shell32.dll");
    int ordinal;
    size_t i;
    for (ordinal = 1; ordinal <= 12; ordinal++) {
        FARPROC at = GetProcAddress(shell, MAKEINTRESOURCEA(ordinal));
        const char *same = at ? "unnamed-here" : "none";
        for (i = 0; at && i < sizeof(names) / sizeof(names[0]); i++) {
            if (GetProcAddress(shell, names[i]) == at)
                same = names[i];
        }
        printf("ord-%d %s\n", ordinal, same);
    }
}

typedef HRESULT(WINAPI *StockFn)(int, UINT, void *);
typedef HRESULT(WINAPI *ExtractFn)(const wchar_t *, int, UINT, HICON *, HICON *, UINT);

static void stock(void)
{
    static const int ids[] = { 23, 78, 79, 80 };
    HMODULE shell = LoadLibraryW(L"shell32.dll");
    StockFn get = (StockFn)GetProcAddress(shell, "SHGetStockIconInfo");
    ExtractFn extract = (ExtractFn)GetProcAddress(shell, MAKEINTRESOURCEA(6));
    size_t i;
    for (i = 0; i < sizeof(ids) / sizeof(ids[0]); i++) {
        struct {
            DWORD cbSize;
            HICON hIcon;
            int iSysImageIndex;
            int iIcon;
            wchar_t szPath[MAX_PATH];
        } info;
        HRESULT hr;
        HICON icon = (HICON)(INT_PTR)0x1234, small = (HICON)(INT_PTR)0x5678;
        ICONINFO ii;
        wchar_t *base;
        memset(&info, 0, sizeof(info));
        info.cbSize = sizeof(info);
        hr = get(ids[i], 0, &info);
        base = wcsrchr(info.szPath, L'\\');
        printf("stock-%d hr=%08lx icon=%s sysindex=%d iIcon=%d file=%ls\n", ids[i], (unsigned long)hr, info.hIcon ? "nonzero" : "0", info.iSysImageIndex, info.iIcon, base ? base + 1 : info.szPath);
        hr = extract(info.szPath, info.iIcon, 0, &icon, NULL, 32);
        printf("stock-%d-extract hr=%08lx icon=%s getinfo=%d\n", ids[i], (unsigned long)hr, icon == (HICON)(INT_PTR)0x1234 ? "untouched" : icon ? "nonzero" : "0", icon && icon != (HICON)(INT_PTR)0x1234 ? GetIconInfo(icon, &ii) : -1);
        hr = extract(info.szPath, info.iIcon, 0, &icon, &small, 32 | (16 << 16));
        printf("stock-%d-extract2 hr=%08lx small=%s\n", ids[i], (unsigned long)hr, small == (HICON)(INT_PTR)0x5678 ? "untouched" : small ? "nonzero" : "0");
    }
}

int main(void)
{
    wchar_t exe[MAX_PATH], appdir[MAX_PATH], temp[MAX_PATH], cwd[MAX_PATH], pathdir[MAX_PATH], sys[MAX_PATH], src[MAX_PATH], path[32768];
    wchar_t *slash;
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    wcscpy(appdir, exe);
    slash = wcsrchr(appdir, L'\\');
    *slash = 0;
    GetTempPathW(MAX_PATH, temp);
    swprintf(cwd, MAX_PATH, L"%sqt1916cwd", temp);
    swprintf(pathdir, MAX_PATH, L"%sqt1916path", temp);
    CreateDirectoryW(cwd, NULL);
    CreateDirectoryW(pathdir, NULL);
    GetSystemDirectoryW(sys, MAX_PATH);
    /* A DLL with a version resource that nothing loads. */
    swprintf(src, MAX_PATH, L"%s\\shlwapi.dll", sys);
    copy_to(src, appdir, L"vfiapp.dll");
    copy_to(src, cwd, L"vficwd.dll");
    copy_to(src, pathdir, L"vfipath.dll");
    {
        wchar_t sub[MAX_PATH];
        swprintf(sub, MAX_PATH, L"%s\\sub", cwd);
        CreateDirectoryW(sub, NULL);
        copy_to(src, sub, L"vfisub.dll");
    }
    {
        wchar_t text[MAX_PATH];
        HANDLE file;
        DWORD written;
        swprintf(text, MAX_PATH, L"%s\\plain.dll", cwd);
        file = CreateFileW(text, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        WriteFile(file, "not a PE", 8, &written, NULL);
        CloseHandle(file);
    }
    GetEnvironmentVariableW(L"PATH", path, 32768);
    {
        static wchar_t grown[32768 + MAX_PATH];
        swprintf(grown, 32768 + MAX_PATH, L"%s;%s", pathdir, path);
        SetEnvironmentVariableW(L"PATH", grown);
    }
    SetCurrentDirectoryW(cwd);
    printf("msvcp140-loaded=%d shlwapi-loaded=%d\n", GetModuleHandleW(L"msvcp140.dll") != NULL, GetModuleHandleW(L"shlwapi.dll") != NULL);
    vfi("loaded", L"kernel32.dll");
    vfi("loaded-upper", L"KERNEL32.DLL");
    vfi("loaded-noext", L"kernel32");
    vfi("system", L"shlwapi.dll");
    vfi("system-noext", L"shlwapi");
    vfi("msvcp140", L"msvcp140.dll");
    vfi("appdir", L"vfiapp.dll");
    vfi("cwd", L"vficwd.dll");
    vfi("path", L"vfipath.dll");
    vfi("relative", L"sub\\vfisub.dll");
    vfi("relative-dot", L".\\vficwd.dll");
    vfi("nowhere", L"vfinowhere.dll");
    vfi("noversion", L"plain.dll");
    vfi("empty", L"");
    printf("msvcp140-loaded-after=%d shlwapi-loaded-after=%d vfiapp-loaded-after=%d\n", GetModuleHandleW(L"msvcp140.dll") != NULL, GetModuleHandleW(L"shlwapi.dll") != NULL, GetModuleHandleW(L"vfiapp.dll") != NULL);
    ordinals();
    stock();
    current_user_key();
    search_path_mode();
    return 0;
}
