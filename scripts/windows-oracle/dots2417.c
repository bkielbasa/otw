/* (#2417) Whose times the "." and ".." entries of a folder have: in a folder
 * under a drive's root and in one deeper, by FindFirstFileW, by
 * NtQueryDirectoryFile (through GetFileInformationByHandleEx) and as cmd's
 * dir prints them. Every folder's times are set apart from the others'.
 * The argument is the drive's letter (C without one). */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static wchar_t ROOT[8], TOP[64], SUB[64], DEEP[64];

static HANDLE open_folder(const wchar_t *path, DWORD access)
{
    return CreateFileW(path, access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                       FILE_FLAG_BACKUP_SEMANTICS, NULL);
}

static void print_time(const char *what, FILETIME ft)
{
    SYSTEMTIME s;
    if (!ft.dwLowDateTime && !ft.dwHighDateTime) {
        printf(" %s=0", what);
        return;
    }
    FileTimeToSystemTime(&ft, &s);
    printf(" %s=%04u-%02u-%02uT%02u:%02u:%02u", what, s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute, s.wSecond);
}

/* The folder's own times, as its handle says them. */
static void own(const char *label, const wchar_t *path)
{
    HANDLE h = open_folder(path, FILE_READ_ATTRIBUTES);
    BY_HANDLE_FILE_INFORMATION i;
    if (h == INVALID_HANDLE_VALUE || !GetFileInformationByHandle(h, &i)) {
        printf("own %s gle=%lu\n", label, GetLastError());
    } else {
        printf("own %s attr=0x%lx", label, i.dwFileAttributes);
        print_time("c", i.ftCreationTime);
        print_time("a", i.ftLastAccessTime);
        print_time("w", i.ftLastWriteTime);
        printf("\n");
    }
    if (h != INVALID_HANDLE_VALUE)
        CloseHandle(h);
}

/* Creation, access and write of year `year`, months 1, 2 and 3. */
static void set_times(const wchar_t *path, WORD year)
{
    HANDLE h = open_folder(path, FILE_WRITE_ATTRIBUTES);
    FILETIME t[3];
    int n;
    for (n = 0; n < 3; n++) {
        SYSTEMTIME s = {0};
        s.wYear = year;
        s.wMonth = (WORD)(n + 1);
        s.wDay = 10;
        s.wHour = 12;
        s.wMinute = 30;
        SystemTimeToFileTime(&s, &t[n]);
    }
    if (h == INVALID_HANDLE_VALUE || !SetFileTime(h, &t[0], &t[1], &t[2]))
        printf("set %u gle=%lu\n", year, GetLastError());
    if (h != INVALID_HANDLE_VALUE)
        CloseHandle(h);
}

static void find(const char *label, const wchar_t *folder)
{
    wchar_t pattern[80];
    WIN32_FIND_DATAW d;
    HANDLE h;
    swprintf(pattern, 80, L"%ls\\*", folder);
    h = FindFirstFileW(pattern, &d);
    if (h == INVALID_HANDLE_VALUE) {
        printf("find %s gle=%lu\n", label, GetLastError());
        return;
    }
    do {
        if (d.cFileName[0] != L'.')
            continue;
        printf("find %s %ls attr=0x%lx", label, d.cFileName, d.dwFileAttributes);
        print_time("c", d.ftCreationTime);
        print_time("a", d.ftLastAccessTime);
        print_time("w", d.ftLastWriteTime);
        printf("\n");
    } while (FindNextFileW(h, &d));
    FindClose(h);
}

static void query(const char *label, const wchar_t *path)
{
    static LONGLONG buffer[8192];
    HANDLE h = open_folder(path, FILE_LIST_DIRECTORY);
    FILE_ID_BOTH_DIR_INFO *e = (FILE_ID_BOTH_DIR_INFO *)buffer;
    if (h == INVALID_HANDLE_VALUE || !GetFileInformationByHandleEx(h, FileIdBothDirectoryInfo, buffer, sizeof buffer)) {
        printf("query %s gle=%lu\n", label, GetLastError());
        return;
    }
    for (;;) {
        if (e->FileName[0] == L'.') {
            FILETIME c, w;
            c.dwLowDateTime = e->CreationTime.LowPart;
            c.dwHighDateTime = e->CreationTime.HighPart;
            w.dwLowDateTime = e->LastWriteTime.LowPart;
            w.dwHighDateTime = e->LastWriteTime.HighPart;
            printf("query %s %.*ls", label, (int)(e->FileNameLength / 2), e->FileName);
            print_time("c", c);
            print_time("w", w);
            printf("\n");
        }
        if (!e->NextEntryOffset)
            break;
        e = (FILE_ID_BOTH_DIR_INFO *)((char *)e + e->NextEntryOffset);
    }
    CloseHandle(h);
}

/* The <DIR> rows dir prints for the folder. */
static void dir(const char *label, const char *options, const wchar_t *folder)
{
    char command[128], line[512];
    FILE *p;
    sprintf(command, "dir %s %ls", options, folder);
    p = _popen(command, "r");
    if (!p)
        return;
    while (fgets(line, sizeof line, p)) {
        if (strstr(line, "<DIR>")) {
            line[strcspn(line, "\r\n")] = 0;
            printf("dir %s|%s|\n", label, line);
        }
    }
    _pclose(p);
}

int main(int argc, char **argv)
{
    char letter = argc > 1 ? argv[1][0] : 'C';
    TIME_ZONE_INFORMATION zone;
    SYSTEMTIME now;
    wchar_t fs[32] = L"";
    swprintf(ROOT, 8, L"%c:\\", letter);
    swprintf(TOP, 64, L"%c:\\dots2417", letter);
    swprintf(SUB, 64, L"%ls\\sub", TOP);
    swprintf(DEEP, 64, L"%ls\\deep", SUB);
    GetTimeZoneInformation(&zone);
    GetVolumeInformationW(ROOT, NULL, 0, NULL, NULL, NULL, fs, 32);
    GetSystemTime(&now);
    printf("fs=%ls bias=%ld now=%04u-%02u-%02u\n", fs, zone.Bias, now.wYear, now.wMonth, now.wDay);
    if (!CreateDirectoryW(TOP, NULL) || !CreateDirectoryW(SUB, NULL) || !CreateDirectoryW(DEEP, NULL))
        printf("mkdir gle=%lu\n", GetLastError());
    /* Deepest first: a folder's write time moves when one is made in it. */
    set_times(DEEP, 2004);
    set_times(SUB, 2003);
    set_times(TOP, 2002);
    own("root", ROOT);
    own("top", TOP);
    own("sub", SUB);
    own("deep", DEEP);
    find("top", TOP);
    find("sub", SUB);
    find("deep", DEEP);
    query("top", TOP);
    query("sub", SUB);
    dir("top", "/a", TOP);
    dir("sub", "/a", SUB);
    dir("top-plain", "", TOP);
    dir("top-c", "/a /t:c", TOP);
    dir("sub-c", "/a /t:c", SUB);
    return 0;
}
