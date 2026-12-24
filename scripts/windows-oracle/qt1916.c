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
 * Sizes are printed as nonzero only (they differ between Windows
 * versions); errors as numbers.
 *
 * cl /nologo /W3 /MT qt1916.c version.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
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
    return 0;
}
