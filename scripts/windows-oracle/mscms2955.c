/* What mscms.dll answers OpenColorProfileW/A, GetColorProfileFromHandle and
 * CloseColorProfile (#2955), which GIMP 3 calls for the display's profile:
 * profiles of this program's own making (in a file and in memory), files
 * that are no profile or not there, and arguments that are wrong. Nothing of
 * the system's profile is printed.
 *
 * cl /nologo /W3 /MT mscms2955.c mscms.lib
 *
 * Every line: WHAT CASE: result error=N and what was written (a size starts
 * as what the case names, a buffer as 0xCC bytes). The last error starts as
 * 0xDEAD (57005). */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <icm.h>
#include <stdio.h>
#include <string.h>

/* A profile's 128-byte header and a tag table of no tags. */
static BYTE profile[132];

static void big(BYTE *at, DWORD value)
{
    at[0] = (BYTE)(value >> 24);
    at[1] = (BYTE)(value >> 16);
    at[2] = (BYTE)(value >> 8);
    at[3] = (BYTE)value;
}

static void make_profile(void)
{
    big(profile, sizeof profile);
    big(profile + 8, 0x02100000);
    memcpy(profile + 12, "mntr", 4);
    memcpy(profile + 16, "RGB ", 4);
    memcpy(profile + 20, "XYZ ", 4);
    memcpy(profile + 36, "acsp", 4);
    big(profile + 68, 0x0000F6D6);
    big(profile + 72, 0x00010000);
    big(profile + 76, 0x0000D32D);
}

static void get(const char *what, HPROFILE handle, int room, int size_pointer)
{
    BYTE buffer[512];
    DWORD size = room < 0 ? sizeof buffer : (DWORD)room;
    BOOL ok;
    DWORD error;
    memset(buffer, 0xCC, sizeof buffer);
    SetLastError(0xdead);
    __try {
        ok = GetColorProfileFromHandle(handle, room == -1 ? NULL : buffer, size_pointer ? &size : NULL);
        error = GetLastError();
        printf("get %s: %d error=%lu size=%lu %s\n", what, ok, error, size_pointer ? size : 0,
               buffer[0] == 0xCC ? "untouched" : memcmp(buffer, profile, sizeof profile) ? "other" : "same");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("get %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

static void close_of(const char *what, HPROFILE handle)
{
    BOOL ok;
    SetLastError(0xdead);
    __try {
        ok = CloseColorProfile(handle);
        printf("close %s: %d error=%lu\n", what, ok, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("close %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

static HPROFILE open_w(const char *what, PROFILE *p, DWORD access, DWORD share, DWORD mode)
{
    HPROFILE handle = NULL;
    SetLastError(0xdead);
    __try {
        handle = OpenColorProfileW(p, access, share, mode);
        printf("open %s: %d error=%lu\n", what, handle != NULL, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("open %s: exception 0x%lx\n", what, GetExceptionCode());
    }
    return handle;
}

/* A profile named by a file; `bytes` is the size the structure says, -1 the
 * name's own with its terminator. */
static HPROFILE file_w(const char *what, const WCHAR *name, DWORD access, DWORD mode, int bytes)
{
    PROFILE p;
    p.dwType = PROFILE_FILENAME;
    p.pProfileData = (PVOID)name;
    p.cbDataSize = bytes >= 0 ? (DWORD)bytes : name ? (DWORD)((wcslen(name) + 1) * sizeof(WCHAR)) : 0;
    return open_w(what, &p, access, FILE_SHARE_READ, mode);
}

static HPROFILE memory_w(const char *what, const BYTE *data, DWORD bytes, DWORD access, DWORD mode)
{
    PROFILE p;
    p.dwType = PROFILE_MEMBUFFER;
    p.pProfileData = (PVOID)data;
    p.cbDataSize = bytes;
    return open_w(what, &p, access, FILE_SHARE_READ, mode);
}

static void write_file(const WCHAR *name, const BYTE *data, DWORD bytes)
{
    HANDLE file = CreateFileW(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD written;
    WriteFile(file, data, bytes, &written, NULL);
    CloseHandle(file);
}

int main(void)
{
    WCHAR good[MAX_PATH], zeros[MAX_PATH], empty[MAX_PATH], missing[MAX_PATH], directory[MAX_PATH], installed[MAX_PATH];
    BYTE blank[132] = {0}, longer[200];
    DWORD bytes;
    HPROFILE h;
    PROFILE p;

    setvbuf(stdout, NULL, _IONBF, 0);
    make_profile();
    GetTempPathW(MAX_PATH, good);
    wcscpy(zeros, good);
    wcscpy(empty, good);
    wcscpy(missing, good);
    wcscat(good, L"good2955.icm");
    wcscat(zeros, L"zeros2955.icm");
    wcscat(empty, L"empty2955.icm");
    wcscat(missing, L"missing2955.icm");
    write_file(good, profile, sizeof profile);
    write_file(zeros, blank, sizeof blank);
    write_file(empty, blank, 0);
    DeleteFileW(missing);
    memset(longer, 0, sizeof longer);
    memcpy(longer, profile, sizeof profile);

    h = file_w("file good", good, PROFILE_READ, OPEN_EXISTING, -1);
    get("file size-only", h, -1, 1);
    get("file short", h, 100, 1);
    get("file exact", h, 132, 1);
    get("file long", h, -2, 1);
    get("file no-size", h, -2, 0);
    close_of("file", h);
    close_of("file again", h);
    get("closed", h, -2, 1);
    close_of("null", NULL);
    close_of("junk", (HPROFILE)(ULONG_PTR)0x1234);
    get("null", NULL, -2, 1);
    get("junk", (HPROFILE)(ULONG_PTR)0x1234, -2, 1);

    close_of("zeros", file_w("file zeros", zeros, PROFILE_READ, OPEN_EXISTING, -1));
    close_of("empty", file_w("file empty", empty, PROFILE_READ, OPEN_EXISTING, -1));
    file_w("file missing", missing, PROFILE_READ, OPEN_EXISTING, -1);
    file_w("file missing-name", L"no-such-profile2955.icm", PROFILE_READ, OPEN_EXISTING, -1);
    file_w("file null-name", NULL, PROFILE_READ, OPEN_EXISTING, -1);
    close_of("size-0", file_w("file size-0", good, PROFILE_READ, OPEN_EXISTING, 0));
    close_of("size-2", file_w("file size-2", good, PROFILE_READ, OPEN_EXISTING, 2));
    close_of("access-0", file_w("file access-0", good, 0, OPEN_EXISTING, -1));
    close_of("access-3", file_w("file access-3", good, 3, OPEN_EXISTING, -1));
    close_of("readwrite", file_w("file readwrite", good, PROFILE_READWRITE, OPEN_EXISTING, -1));
    close_of("mode-0", file_w("file mode-0", good, PROFILE_READ, 0, -1));
    close_of("create-new", file_w("file create-new", good, PROFILE_READ, CREATE_NEW, -1));
    close_of("open-always", file_w("file open-always", good, PROFILE_READ, OPEN_ALWAYS, -1));

    /* A name alone is looked for in the colour folder. */
    bytes = sizeof directory;
    if (GetColorDirectoryW(NULL, directory, &bytes)) {
        WIN32_FIND_DATAW found;
        HANDLE find;
        swprintf(installed, MAX_PATH, L"%ls\\*.icm", directory);
        find = FindFirstFileW(installed, &found);
        if (find != INVALID_HANDLE_VALUE) {
            h = file_w("file installed-name", found.cFileName, PROFILE_READ, OPEN_EXISTING, -1);
            close_of("installed-name", h);
            swprintf(installed, MAX_PATH, L"%ls\\%ls", directory, found.cFileName);
            h = file_w("file installed-path", installed, PROFILE_READ, OPEN_EXISTING, -1);
            close_of("installed-path", h);
            FindClose(find);
        }
    }
    SetCurrentDirectoryW(good[0] ? L"." : L".");
    write_file(L"here2955.icm", profile, sizeof profile);
    close_of("current-folder-name", file_w("file current-folder-name", L"here2955.icm", PROFILE_READ, OPEN_EXISTING, -1));
    close_of("current-folder-path", file_w("file current-folder-path", L".\\here2955.icm", PROFILE_READ, OPEN_EXISTING, -1));
    DeleteFileW(L"here2955.icm");

    h = memory_w("memory good", profile, sizeof profile, PROFILE_READ, OPEN_EXISTING);
    get("memory size-only", h, -1, 1);
    get("memory exact", h, 132, 1);
    close_of("memory", h);
    h = memory_w("memory longer", longer, sizeof longer, PROFILE_READ, OPEN_EXISTING);
    get("memory longer", h, -2, 1);
    close_of("memory longer", h);
    close_of("memory zeros", memory_w("memory zeros", blank, sizeof blank, PROFILE_READ, OPEN_EXISTING));
    close_of("memory short", memory_w("memory short", profile, 100, PROFILE_READ, OPEN_EXISTING));
    close_of("memory empty", memory_w("memory empty", profile, 0, PROFILE_READ, OPEN_EXISTING));
    close_of("memory null", memory_w("memory null", NULL, sizeof profile, PROFILE_READ, OPEN_EXISTING));
    close_of("memory mode-0", memory_w("memory mode-0", profile, sizeof profile, PROFILE_READ, 0));

    open_w("null-profile", NULL, PROFILE_READ, FILE_SHARE_READ, OPEN_EXISTING);
    p.dwType = 0;
    p.pProfileData = profile;
    p.cbDataSize = sizeof profile;
    close_of("type-0", open_w("type-0", &p, PROFILE_READ, FILE_SHARE_READ, OPEN_EXISTING));
    p.dwType = 3;
    close_of("type-3", open_w("type-3", &p, PROFILE_READ, FILE_SHARE_READ, OPEN_EXISTING));

    DeleteFileW(good);
    DeleteFileW(zeros);
    DeleteFileW(empty);
    return 0;
}
