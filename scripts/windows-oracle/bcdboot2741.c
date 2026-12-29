/* The programs of the system folders that programs ask the existence or
 * version of (#2741): which of them each folder has, their attributes and
 * their version resource's numbers. Prints numbers only. */
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "version.lib")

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

int main(void)
{
    wchar_t windows[MAX_PATH], system[MAX_PATH], wow64[MAX_PATH];
    unsigned i;
    void *old = NULL;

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
